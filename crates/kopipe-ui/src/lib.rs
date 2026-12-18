use gpui_kit::component::input::{Escape as InputEscape, Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::*;
use kopipe_core::{ContentKind, ThemePalette};

gpui_kit::actions!(kopipe, [Quit, SelectNext, SelectPrev]);

#[derive(Debug, Clone)]
pub struct PreviewItem {
    pub title: String,
    pub body: String,
    pub kind: ContentKind,
    pub source_app: String,
    pub pinned: bool,
}

pub struct SpikeWindow {
    palette: ThemePalette,
    search_input: Entity<InputState>,
    query: String,
    items: Vec<PreviewItem>,
    selected_idx: usize,
    _subscriptions: Vec<Subscription>,
}

impl SpikeWindow {
    pub fn new(palette: ThemePalette, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("履歴を検索... (日本語 IME 入力テスト可)")
                .clean_on_escape()
        });
        window.focus(&search_input.focus_handle(cx), cx);

        let sub = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = state.read(cx).value().to_string();
                    this.selected_idx = 0;
                    cx.notify();
                }
            },
        );

        let items = vec![
            PreviewItem {
                title: "日本語のクリップボード履歴テスト".to_string(),
                body: "kopipe は Rust + GPUI で動作する高速クリップボードマネージャーです。\nOmarchy のテーマにライブ追従します。".to_string(),
                kind: ContentKind::Text,
                source_app: "ghostty".to_string(),
                pinned: true,
            },
            PreviewItem {
                title: "https://atuin.sh/".to_string(),
                body: "https://atuin.sh/\nAtuin-inspired append-only sync record architecture.".to_string(),
                kind: ContentKind::Url,
                source_app: "firefox".to_string(),
                pinned: false,
            },
            PreviewItem {
                title: "#89B4FA".to_string(),
                body: "HEX: #89B4FA\nRGB: rgb(137, 180, 250)\nOKLCH: oklch(0.76 0.11 259)".to_string(),
                kind: ContentKind::Color,
                source_app: "hyprpicker".to_string(),
                pinned: false,
            },
            PreviewItem {
                title: "cargo test --workspace".to_string(),
                body: "cargo test --workspace --offline\nMilestone 0 GPUI + gpui-kit spike verified.".to_string(),
                kind: ContentKind::Code,
                source_app: "Alacritty".to_string(),
                pinned: false,
            },
        ];

        Self {
            palette,
            search_input,
            query: String::new(),
            items,
            selected_idx: 0,
            _subscriptions: vec![sub],
        }
    }

    fn filtered_items(&self) -> Vec<&PreviewItem> {
        filter_preview_items(&self.items, &self.query)
    }

    fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        let len = self.filtered_items().len();
        if len > 0 {
            self.selected_idx = (self.selected_idx + 1) % len;
            cx.notify();
        }
    }

    fn select_prev(&mut self, _: &SelectPrev, _window: &mut Window, cx: &mut Context<Self>) {
        let len = self.filtered_items().len();
        if len > 0 {
            self.selected_idx = (self.selected_idx + len - 1) % len;
            cx.notify();
        }
    }

    fn quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    fn quit_on_input_escape(
        &mut self,
        _: &InputEscape,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.quit();
    }
}

impl Render for SpikeWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered = self.filtered_items();
        let selected_idx = self.selected_idx.min(filtered.len().saturating_sub(1));
        let selected_item = filtered.get(selected_idx).copied().cloned();
        let palette = self.palette.clone();

        div()
            .key_context("KopipePopup")
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::quit_on_input_escape))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .v_flex()
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.foreground))
            .border_1()
            .border_color(rgb(palette.border))
            .p_3()
            .gap_3()
            // Top bar: search input + theme badge
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.search_input)))
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .text_color(rgb(palette.accent))
                            .text_xs()
                            .child(format!("kopipe · {}", palette.name)),
                    ),
            )
            // Category bar
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .text_xs()
                    .child(category_pill("履歴", true, &palette))
                    .child(category_pill("ピン", false, &palette))
                    .child(category_pill("スニペット", false, &palette))
                    .child(category_pill("ファイル", false, &palette))
                    .child(category_pill("カラー", false, &palette)),
            )
            // Main 2-pane content
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    // Left list pane
                    .child(
                        div()
                            .v_flex()
                            .w(px(340.0))
                            .h_full()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .p_2()
                            .gap_1()
                            .children(filtered.iter().enumerate().map(|(idx, item)| {
                                let is_selected = idx == selected_idx;
                                let row_bg = if is_selected {
                                    rgb(palette.selection_bg)
                                } else {
                                    rgb(palette.surface)
                                };
                                let row_fg = if is_selected {
                                    rgb(palette.selection_fg)
                                } else {
                                    rgb(palette.foreground)
                                };
                                div()
                                    .id(("history-row", idx))
                                    .v_flex()
                                    .px_2()
                                    .py_1p5()
                                    .rounded_sm()
                                    .bg(row_bg)
                                    .text_color(row_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_idx = idx;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .text_sm()
                                            .child(format!("{}. {}", idx + 1, item.title))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette.muted))
                                                    .child(item.kind.label()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(format!(
                                                "{}{}",
                                                item.source_app,
                                                if item.pinned { " · PIN" } else { "" }
                                            )),
                                    )
                            })),
                    )
                    // Right preview pane
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .h_full()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .p_3()
                            .gap_2()
                            .children(selected_item.map(|item| {
                                div()
                                    .v_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(rgb(palette.accent))
                                                    .child(item.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette.muted))
                                                    .child(format!(
                                                        "{} · {}",
                                                        item.kind.label(),
                                                        item.source_app
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .p_2()
                                            .rounded_sm()
                                            .bg(rgb(palette.background))
                                            .text_sm()
                                            .child(item.body.clone()),
                                    )
                            })),
                    ),
            )
            // Footer hints
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(palette.muted))
                    .child("Ctrl+N / Ctrl+P: 移動 · Esc: 閉じる")
                    .child(format!("{} 件表示", filtered.len())),
            )
    }
}

fn category_pill(label: &str, active: bool, palette: &ThemePalette) -> impl IntoElement {
    let (bg, fg) = if active {
        (rgb(palette.accent), rgb(palette.background))
    } else {
        (rgb(palette.surface), rgb(palette.muted))
    };
    div()
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg)
        .text_color(fg)
        .child(label.to_string())
}

pub fn run_ui_spike() {
    let palette = kopipe_platform_linux::load_omarchy_theme();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new("escape", Quit, Some("KopipePopup")),
                KeyBinding::new("ctrl-n", SelectNext, Some("KopipePopup")),
                KeyBinding::new("down", SelectNext, Some("KopipePopup")),
                KeyBinding::new("ctrl-p", SelectPrev, Some("KopipePopup")),
                KeyBinding::new("up", SelectPrev, Some("KopipePopup")),
            ]);

            let overlay_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(860.0), px(560.0)),
                    cx,
                ))),
                titlebar: None,
                window_background: WindowBackgroundAppearance::Transparent,
                focus: true,
                show: true,
                kind: WindowKind::LayerShell(LayerShellOptions {
                    namespace: "kopipe".to_string(),
                    layer: Layer::Overlay,
                    anchor: Anchor::empty(),
                    exclusive_zone: None,
                    exclusive_edge: None,
                    margin: None,
                    keyboard_interactivity: KeyboardInteractivity::Exclusive,
                }),
                app_id: Some("kopipe".to_string()),
                ..Default::default()
            };

            let fallback_palette = palette.clone();
            let open_task = gpui_kit::open_window(overlay_options, cx, move |window, cx| {
                cx.new(|cx| SpikeWindow::new(palette.clone(), window, cx))
            });

            cx.spawn(async move |cx| {
                if open_task.await.is_err() {
                    let _ = cx.update(|cx| {
                        let fallback_options = WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                None,
                                size(px(860.0), px(560.0)),
                                cx,
                            ))),
                            titlebar: None,
                            window_background: WindowBackgroundAppearance::Transparent,
                            focus: true,
                            show: true,
                            kind: WindowKind::PopUp,
                            app_id: Some("kopipe".to_string()),
                            ..Default::default()
                        };
                        gpui_kit::open_window(fallback_options, cx, move |window, cx| {
                            cx.new(|cx| SpikeWindow::new(fallback_palette.clone(), window, cx))
                        })
                        .detach_and_log_err(cx);
                    });
                }
            })
            .detach();
        });
}

pub fn filter_preview_items<'a>(items: &'a [PreviewItem], query: &str) -> Vec<&'a PreviewItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.iter().collect();
    }
    items
        .iter()
        .filter(|item| {
            item.title.to_lowercase().contains(&q)
                || item.body.to_lowercase().contains(&q)
                || item.source_app.to_lowercase().contains(&q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{PreviewItem, filter_preview_items};
    use kopipe_core::ContentKind;

    #[test]
    fn filters_japanese_and_app_metadata() {
        let items = vec![
            PreviewItem {
                title: "日本語テスト".to_string(),
                body: "クリップボード履歴".to_string(),
                kind: ContentKind::Text,
                source_app: "ghostty".to_string(),
                pinned: true,
            },
            PreviewItem {
                title: "https://atuin.sh/".to_string(),
                body: "sync".to_string(),
                kind: ContentKind::Url,
                source_app: "firefox".to_string(),
                pinned: false,
            },
        ];

        assert_eq!(filter_preview_items(&items, "日本語").len(), 1);
        assert_eq!(filter_preview_items(&items, "FIREFOX").len(), 1);
        assert_eq!(filter_preview_items(&items, "").len(), 2);
        assert_eq!(filter_preview_items(&items, "存在しない").len(), 0);
    }
}
