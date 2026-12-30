use super::SettingValue;
use crate::{KopipeWindow, hex_alpha, icons};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(super) const FIRST_TAB: usize = 3;

impl KopipeWindow {
    pub(super) fn render_settings_tabs_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let draft = &self.settings_draft;
        let (enabled_tabs, disabled_tabs) = self.settings_tab_lists();
        let enabled_count = enabled_tabs.len();

        let surf = self.surface_alpha();
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        let pos = draft.ui.position.to_ascii_lowercase();
        let pos_options = vec![
            (
                t.pick("Caret", "カーソル", "光标", "커서"),
                pos != "mouse" && pos != "center",
            ),
            (t.pick("Mouse", "マウス", "鼠标", "마우스"), pos == "mouse"),
            (t.pick("Center", "中央", "居中", "중앙"), pos == "center"),
        ];

        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "layout-position",
                t.pick("Popup position", "表示位置", "弹窗位置", "팝업 위치"),
                t.pick(
                    "Follow the caret or mouse when the popup fits. Otherwise, center it on screen.",
                    "画面内に収まるときだけカーソルやマウスに追従し、はみ出す場合は中央に表示します。",
                    "有足够空间时跟随光标或鼠标，否则居中显示。",
                    "공간이 충분할 때만 커서나 마우스를 따라갑니다. 화면을 벗어나면 중앙에 표시합니다.",
                ),
                SettingValue::Segmented {
                    options: pos_options,
                    on_pick: |this, oi| {
                        this.settings_draft.ui.position =
                            ["cursor", "mouse", "center"][oi.min(2)].to_string();
                    },
                },
                cx,
            ))
            .child({
                let compact_key = self.key_label(kopipe_core::UiKeyAction::ToggleCompact);
                let compact_desc = match t.0 {
                    kopipe_core::UiLanguage::En => format!(
                        "Hide the right preview pane by default for a tighter list view (toggle anytime with {compact_key})."
                    ),
                    kopipe_core::UiLanguage::Ja => format!(
                        "既定で右側のプレビュー欄を隠し、一覧をすっきり表示します（{compact_key} でいつでも切り替えられます）。"
                    ),
                    kopipe_core::UiLanguage::Zh => format!(
                        "默认隐藏右侧预览栏以获得更紧凑的列表（随时可按 {compact_key} 切换）。"
                    ),
                    kopipe_core::UiLanguage::Ko => format!(
                        "기본으로 오른쪽 미리보기를 숨겨 목록을 간결하게 표시합니다({compact_key} 로 언제든 전환 가능)."
                    ),
                };
                self.setting_card(
                    1,
                    "layout-compact",
                    t.pick(
                        "Compact Mode (Single-Pane List)",
                        "コンパクト表示（1ペイン一覧）",
                        "紧凑模式（单栏列表）",
                        "컴팩트 모드 (단일 목록)",
                    ),
                    compact_desc,
                    SettingValue::Toggle(draft.ui.compact_mode),
                    cx,
                )
            })
            .child(self.setting_card(
                2,
                "layout-pins-first",
                t.pick(
                    "Show pinned clips first",
                    "ピン留めを先頭に表示",
                    "置顶内容优先显示",
                    "고정 항목 먼저 표시",
                ),
                t.pick(
                    "With no search, put pins above recent clips. Turn off to sort by last use.",
                    "未検索時にピン留めを先頭にまとめます。オフにすると最後に使った順に並びます。",
                    "未搜索时将置顶内容排在最近使用的内容前。关闭后按最后使用时间排序。",
                    "검색하지 않을 때 고정 항목을 먼저 표시합니다. 끄면 최근 사용순으로 정렬합니다.",
                ),
                SettingValue::Toggle(draft.ui.pins_first),
                cx,
            ))
            .children(enabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                let focus_idx = FIRST_TAB + idx;
                let focused = self.settings_focus_idx == focus_idx;
                let tab_for_toggle = tab_id.clone();
                let tab_for_up = tab_id.clone();
                let tab_for_down = tab_id.clone();
                let can_up = idx > 0;
                let can_down = idx + 1 < enabled_count;
                let can_hide = enabled_count > 1;
                let row = div()
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if focused { hover_bg } else { surf })
                    .border_1()
                    .border_color(if focused {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        div()
                            .id(("tab-toggle-on", idx))
                            .h_flex()
                            .items_center()
                            .gap_2p5()
                            .flex_1()
                            .min_w_0()
                            .when(can_hide, |el| el.cursor_pointer().active(|s| s.opacity(0.8)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.settings_focus_idx = focus_idx;
                                if this.settings_draft.ui.tabs.len() > 1 {
                                    this.settings_draft
                                        .ui
                                        .tabs
                                        .retain(|t| !t.eq_ignore_ascii_case(&tab_for_toggle));
                                    this.settings_status = None;
                                }
                                let focus = this.settings_focus.clone();
                                window.focus(&focus, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.accent))
                                    .text_color(rgb(palette.background))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("ON"),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .child(icons::icon_glyph(
                                                icons::category_icon_by_id(tab_id),
                                                rgb(palette.accent),
                                            ))
                                            .child(t.tab_label(tab_id)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(t.tab_description(tab_id)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .id(("tab-up", idx))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(if can_up {
                                        rgb(palette.foreground)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .when(!can_up, |el| el.opacity(0.45))
                                    .text_xs()
                                    .when(can_up, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.75))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .settings_draft
                                                    .ui
                                                    .tabs
                                                    .iter()
                                                    .position(|t| {
                                                        t.eq_ignore_ascii_case(&tab_for_up)
                                                    })
                                                    && pos > 0
                                                {
                                                    this.settings_draft
                                                        .ui
                                                        .tabs
                                                        .swap(pos, pos - 1);
                                                    this.settings_focus_idx =
                                                        focus_idx.saturating_sub(1);
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            }))
                                    })
                                    .child(icons::CHEVRON_UP),
                            )
                            .child(
                                div()
                                    .id(("tab-down", idx))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(if can_down {
                                        rgb(palette.foreground)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .when(!can_down, |el| el.opacity(0.45))
                                    .text_xs()
                                    .when(can_down, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.75))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .settings_draft
                                                    .ui
                                                    .tabs
                                                    .iter()
                                                    .position(|t| {
                                                        t.eq_ignore_ascii_case(&tab_for_down)
                                                    })
                                                    && pos + 1 < this.settings_draft.ui.tabs.len()
                                                {
                                                    this.settings_draft
                                                        .ui
                                                        .tabs
                                                        .swap(pos, pos + 1);
                                                    this.settings_focus_idx = focus_idx + 1;
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            }))
                                    })
                                    .child(icons::CHEVRON_DOWN),
                            ),
                    );
                if idx == 0 {
                    div()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .pt_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.muted))
                                .child(t.pick(
                                    "Visible tabs · Click or Space to hide, ← / → or arrows to reorder",
                                    "表示するタブ · クリック／Space で非表示、← / → または矢印ボタンで並べ替え",
                                    "可见标签页 · 点击或按 Space 隐藏，← / → 或箭头调整顺序",
                                    "표시할 탭 · 클릭/Space로 숨기기, ← / → 또는 화살표로 순서 변경",
                                )),
                        )
                        .child(row)
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }))
            .children(disabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                let focus_idx = FIRST_TAB + enabled_count + idx;
                let focused = self.settings_focus_idx == focus_idx;
                let tab_for_enable = tab_id.clone();
                let row = div()
                    .id(("tab-toggle-off", idx))
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if focused { hover_bg } else { surf })
                    .border_1()
                    .border_color(if focused {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| s.opacity(0.85))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_focus_idx = focus_idx;
                        this.settings_draft.ui.tabs.push(tab_for_enable.clone());
                        this.settings_status = None;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(self.inner_alpha())
                            .text_color(rgb(palette.muted))
                            .text_xs()
                            .child("OFF"),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.muted))
                                    .child(icons::icon_glyph(
                                        icons::category_icon_by_id(tab_id),
                                        rgb(palette.muted),
                                    ))
                                    .child(t.tab_label(tab_id)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.tab_description(tab_id)),
                            ),
                    );
                if idx == 0 {
                    div()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .pt_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.muted))
                                .child(t.pick(
                                    "Hidden tabs · Click or Space to show",
                                    "非表示のタブ · クリック／Space で表示",
                                    "隐藏的标签页 · 点击或按 Space 显示",
                                    "숨긴 탭 · 클릭/Space로 표시",
                                )),
                        )
                        .child(row)
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }))
            .into_any_element()
    }
}
