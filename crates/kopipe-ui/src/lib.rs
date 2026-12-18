use gpui_kit::component::input::{Escape as InputEscape, Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, HistoryQuery, KopipeConfig,
    KopipeMatcher, PasteBackend, PasteStrategy, ThemePalette, WindowContext,
};
use kopipe_ipc::{IpcRequest, IpcResponse, default_socket_path, send_request};
use kopipe_platform_linux::{HyprlandBackend, WaylandClipboardBackend};
use kopipe_store::{BlobStore, Store, now_ms};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::thread;

const PIN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/></svg>"#;

fn pin_icon(color: Rgba) -> impl IntoElement {
    Icon::default().data(PIN_SVG).size_3p5().text_color(color)
}

gpui_kit::actions!(
    kopipe,
    [
        Quit,
        SelectNext,
        SelectPrev,
        NextCategory,
        PrevCategory,
        TogglePin,
        DeleteSelected,
        PasteSelected,
        CopyOnlySelected,
        QuickPaste1,
        QuickPaste2,
        QuickPaste3,
        QuickPaste4,
        QuickPaste5,
        QuickPaste6,
        QuickPaste7,
        QuickPaste8,
        QuickPaste9,
    ]
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryTab {
    All,
    Pinned,
    Text,
    Images,
    Links,
    Files,
    Colors,
}

impl CategoryTab {
    pub const ALL: [CategoryTab; 7] = [
        Self::All,
        Self::Pinned,
        Self::Text,
        Self::Images,
        Self::Links,
        Self::Files,
        Self::Colors,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Pinned => "Pinned",
            Self::Text => "Text",
            Self::Images => "Images",
            Self::Links => "Links",
            Self::Files => "Files",
            Self::Colors => "Colors",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&c| c == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|&c| c == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn matches(self, item: &HistoryItem) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => item.pinned,
            Self::Text => matches!(item.kind, ContentKind::Text | ContentKind::Code),
            Self::Images => item.kind == ContentKind::Image,
            Self::Links => item.kind == ContentKind::Url,
            Self::Files => item.kind == ContentKind::File,
            Self::Colors => item.kind == ContentKind::Color,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DaemonStatus {
    Live,
    Paused,
    Offline,
}

impl DaemonStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Paused => "Paused",
            Self::Offline => "Offline",
        }
    }
}

pub struct KopipeWindow {
    palette: ThemePalette,
    search_input: Entity<InputState>,
    query: String,
    category: CategoryTab,
    items: Vec<HistoryItem>,
    selected_idx: usize,
    daemon_status: DaemonStatus,
    target_window: Option<WindowContext>,
    blobs_dir: PathBuf,
    _subscriptions: Vec<Subscription>,
}

impl KopipeWindow {
    pub fn new(
        palette: ThemePalette,
        target_window: Option<WindowContext>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Warm embedded Romaji/Kanji dictionary off the UI thread.
        thread::spawn(kopipe_core::warm_romaji_dictionary);

        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search history (Romaji supported for Japanese)...")
                .clean_on_escape()
        });
        window.focus(&search_input.focus_handle(cx), cx);

        let sub = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    this.query = state.read(cx).value().to_string();
                    this.selected_idx = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    let strategy = if *shift {
                        PasteStrategy::CopyOnly
                    } else {
                        PasteStrategy::Auto
                    };
                    this.activate_selected(strategy, cx);
                }
                _ => {}
            },
        );

        let (daemon_status, items) = load_initial_items();
        let blobs_dir = kopipe_core::default_data_dir().join("blobs");

        Self {
            palette,
            search_input,
            query: String::new(),
            category: CategoryTab::All,
            items,
            selected_idx: 0,
            daemon_status,
            target_window,
            blobs_dir,
            _subscriptions: vec![sub],
        }
    }

    fn visible_items(&self) -> Vec<&HistoryItem> {
        filter_history_items(&self.items, self.category, &self.query)
    }

    fn activate_index(&mut self, index: usize, strategy: PasteStrategy, cx: &mut Context<Self>) {
        let Some(item) = self.visible_items().get(index).copied().cloned() else {
            return;
        };
        perform_paste_or_copy(&item, strategy, self.target_window.clone());
        cx.quit();
    }

    fn activate_selected(&mut self, strategy: PasteStrategy, cx: &mut Context<Self>) {
        let visible = self.visible_items();
        if visible.is_empty() {
            return;
        }
        let idx = self.selected_idx.min(visible.len() - 1);
        self.activate_index(idx, strategy, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        let len = self.visible_items().len();
        if len > 0 {
            self.selected_idx = (self.selected_idx + 1) % len;
            cx.notify();
        }
    }

    fn select_prev(&mut self, _: &SelectPrev, _window: &mut Window, cx: &mut Context<Self>) {
        let len = self.visible_items().len();
        if len > 0 {
            self.selected_idx = (self.selected_idx + len - 1) % len;
            cx.notify();
        }
    }

    fn next_category(&mut self, _: &NextCategory, _window: &mut Window, cx: &mut Context<Self>) {
        self.category = self.category.next();
        self.selected_idx = 0;
        cx.notify();
    }

    fn prev_category(&mut self, _: &PrevCategory, _window: &mut Window, cx: &mut Context<Self>) {
        self.category = self.category.prev();
        self.selected_idx = 0;
        cx.notify();
    }

    fn toggle_pin(&mut self, _: &TogglePin, _window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_items();
        let Some(item) = visible
            .get(self.selected_idx.min(visible.len().saturating_sub(1)))
            .copied()
        else {
            return;
        };
        let id = item.id;
        let new_state = toggle_pin_backend(id);
        if let Some(pinned) = new_state {
            if let Some(entry) = self.items.iter_mut().find(|i| i.id == id) {
                entry.pinned = pinned;
            }
            cx.notify();
        }
    }

    fn delete_selected(
        &mut self,
        _: &DeleteSelected,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible = self.visible_items();
        let Some(item) = visible
            .get(self.selected_idx.min(visible.len().saturating_sub(1)))
            .copied()
        else {
            return;
        };
        let id = item.id;
        delete_item_backend(id);
        self.items.retain(|i| i.id != id);
        let new_len = self.visible_items().len();
        if new_len == 0 {
            self.selected_idx = 0;
        } else if self.selected_idx >= new_len {
            self.selected_idx = new_len - 1;
        }
        cx.notify();
    }

    fn paste_selected(&mut self, _: &PasteSelected, _window: &mut Window, cx: &mut Context<Self>) {
        self.activate_selected(PasteStrategy::Auto, cx);
    }

    fn copy_only_selected(
        &mut self,
        _: &CopyOnlySelected,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_selected(PasteStrategy::CopyOnly, cx);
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

    fn blob_path_for(&self, hash: &str) -> PathBuf {
        let prefix = hash.get(..2).unwrap_or("00");
        self.blobs_dir.join(prefix).join(hash)
    }
}

impl Render for KopipeWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_items();
        let visible_len = visible.len();
        let selected_idx = self.selected_idx.min(visible_len.saturating_sub(1));
        let selected_item = visible.get(selected_idx).copied().cloned();
        let palette = self.palette.clone();
        let now = now_ms();

        let status_badge = match self.daemon_status {
            DaemonStatus::Live => rgb(palette.accent),
            DaemonStatus::Paused => rgb(palette.muted),
            DaemonStatus::Offline => rgb(palette.muted),
        };

        let target_label = self
            .target_window
            .as_ref()
            .filter(|w| !w.app_class.is_empty())
            .map(|w| format!("-> {}", w.app_class));

        div()
            .key_context("KopipePopup")
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::quit_on_input_escape))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::next_category))
            .on_action(cx.listener(Self::prev_category))
            .on_action(cx.listener(Self::toggle_pin))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::paste_selected))
            .on_action(cx.listener(Self::copy_only_selected))
            .on_action(cx.listener(|this, _: &QuickPaste1, _, cx| {
                this.activate_index(0, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste2, _, cx| {
                this.activate_index(1, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste3, _, cx| {
                this.activate_index(2, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste4, _, cx| {
                this.activate_index(3, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste5, _, cx| {
                this.activate_index(4, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste6, _, cx| {
                this.activate_index(5, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste7, _, cx| {
                this.activate_index(6, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste8, _, cx| {
                this.activate_index(7, PasteStrategy::Auto, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickPaste9, _, cx| {
                this.activate_index(8, PasteStrategy::Auto, cx)
            }))
            .v_flex()
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.foreground))
            .border_1()
            .border_color(rgb(palette.border))
            .p_3()
            .gap_2p5()
            // Top search bar + status badges
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.search_input)))
                    .children(target_label.map(|lbl| {
                        div()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .text_color(rgb(palette.muted))
                            .text_xs()
                            .child(lbl)
                    }))
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .text_color(status_badge)
                            .text_xs()
                            .child(format!("kopipe · {}", self.daemon_status.label())),
                    ),
            )
            // Category pills
            .child(
                div()
                    .h_flex()
                    .gap_1p5()
                    .text_xs()
                    .children(CategoryTab::ALL.iter().copied().map(|tab| {
                        let active = tab == self.category;
                        let (bg, fg) = if active {
                            (rgb(palette.accent), rgb(palette.background))
                        } else {
                            (rgb(palette.surface), rgb(palette.muted))
                        };
                        div()
                            .id(("cat-tab", tab as usize))
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(bg)
                            .text_color(fg)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.category = tab;
                                this.selected_idx = 0;
                                cx.notify();
                            }))
                            .when(tab == CategoryTab::Pinned, |el| el.child(pin_icon(fg)))
                            .child(tab.label())
                    })),
            )
            // Main 2-pane area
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
                            .w(px(350.0))
                            .h_full()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .p_1p5()
                            .gap_1()
                            .overflow_hidden()
                            .when(visible_len == 0, |el| {
                                let msg = if self.items.is_empty()
                                    && self.daemon_status == DaemonStatus::Offline
                                {
                                    "No items yet. Run `kopipe daemon` to record copies."
                                } else {
                                    "No matching items."
                                };
                                el.items_center().justify_center().child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(palette.muted))
                                        .child(msg),
                                )
                            })
                            .children(visible.iter().take(12).enumerate().map(|(idx, item)| {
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
                                let title = compact_preview(item);
                                let num_prefix = if idx < 9 {
                                    format!("{}. ", idx + 1)
                                } else {
                                    String::new()
                                };
                                let meta = format!(
                                    "{} · {}",
                                    item.source_app.as_deref().unwrap_or("unknown"),
                                    format_relative_time(now, item.last_used_at_ms),
                                );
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
                                        if this.selected_idx == idx {
                                            this.activate_index(idx, PasteStrategy::Auto, cx);
                                        } else {
                                            this.selected_idx = idx;
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_2()
                                            .text_sm()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .child(format!("{num_prefix}{title}")),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .when(item.pinned, |el| {
                                                        el.child(pin_icon(rgb(palette.accent)))
                                                    })
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(palette.muted))
                                                            .child(item.kind.label()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(meta),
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
                            .gap_2p5()
                            .overflow_hidden()
                            .children(selected_item.map(|item| {
                                let img_path = if item.kind == ContentKind::Image {
                                    item.blob_hash
                                        .as_deref()
                                        .map(|h| self.blob_path_for(h))
                                        .filter(|p| p.exists())
                                } else {
                                    None
                                };
                                let swatch_rgb = if item.kind == ContentKind::Color {
                                    item.text_content
                                        .as_deref()
                                        .and_then(parse_hex_color)
                                } else {
                                    None
                                };

                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .gap_2p5()
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .text_sm()
                                                    .text_color(rgb(palette.accent))
                                                    .when(item.pinned, |el| {
                                                        el.child(pin_icon(rgb(palette.accent)))
                                                    })
                                                    .child(item.kind.label()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette.muted))
                                                    .child(format!(
                                                        "{} · {} uses · {}",
                                                        item.source_app
                                                            .as_deref()
                                                            .unwrap_or("unknown"),
                                                        item.use_count,
                                                        format_bytes(item.byte_size)
                                                    )),
                                            ),
                                    )
                                    .children(swatch_rgb.map(|hex| {
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_3()
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgb(palette.background))
                                            .child(
                                                div()
                                                    .w(px(36.0))
                                                    .h(px(36.0))
                                                    .rounded_md()
                                                    .border_1()
                                                    .border_color(rgb(palette.border))
                                                    .bg(rgb(hex)),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .child(
                                                        item.text_content
                                                            .clone()
                                                            .unwrap_or_default(),
                                                    ),
                                            )
                                    }))
                                    .children(img_path.map(|path| {
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .items_center()
                                            .justify_center()
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgb(palette.background))
                                            .child(
                                                img(path)
                                                    .max_w_full()
                                                    .max_h(px(320.0))
                                                    .object_fit(ObjectFit::Contain),
                                            )
                                    }))
                                    .when(item.kind != ContentKind::Image, |el| {
                                        el.child(
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .overflow_hidden()
                                                .p_2p5()
                                                .rounded_md()
                                                .bg(rgb(palette.background))
                                                .text_sm()
                                                .child(
                                                    item.text_content
                                                        .as_deref()
                                                        .unwrap_or("")
                                                        .chars()
                                                        .take(2000)
                                                        .collect::<String>(),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(format!("Host: {}", item.hostname))
                                            .child(format!(
                                                "Copied {}",
                                                format_relative_time(now, item.created_at_ms)
                                            )),
                                    )
                            })),
                    ),
            )
            // Footer shortcut hints
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(palette.muted))
                    .child("Enter Paste · Shift+Enter Copy · Alt+1-9 Quick · Ctrl+N/P Move · Ctrl+S Pin · Ctrl+D Del · Tab Filter · Esc Close")
                    .child(format!("{visible_len} items")),
            )
    }
}

pub fn run_ui(target_window: Option<WindowContext>) {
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
                KeyBinding::new("tab", NextCategory, Some("KopipePopup")),
                KeyBinding::new("shift-tab", PrevCategory, Some("KopipePopup")),
                KeyBinding::new("ctrl-s", TogglePin, Some("KopipePopup")),
                KeyBinding::new("ctrl-d", DeleteSelected, Some("KopipePopup")),
                KeyBinding::new("enter", PasteSelected, Some("KopipePopup")),
                KeyBinding::new("shift-enter", CopyOnlySelected, Some("KopipePopup")),
                KeyBinding::new("alt-1", QuickPaste1, Some("KopipePopup")),
                KeyBinding::new("alt-2", QuickPaste2, Some("KopipePopup")),
                KeyBinding::new("alt-3", QuickPaste3, Some("KopipePopup")),
                KeyBinding::new("alt-4", QuickPaste4, Some("KopipePopup")),
                KeyBinding::new("alt-5", QuickPaste5, Some("KopipePopup")),
                KeyBinding::new("alt-6", QuickPaste6, Some("KopipePopup")),
                KeyBinding::new("alt-7", QuickPaste7, Some("KopipePopup")),
                KeyBinding::new("alt-8", QuickPaste8, Some("KopipePopup")),
                KeyBinding::new("alt-9", QuickPaste9, Some("KopipePopup")),
            ]);

            let overlay_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(900.0), px(580.0)),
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
            let fallback_target = target_window.clone();
            let open_task = gpui_kit::open_window(overlay_options, cx, move |window, cx| {
                cx.new(|cx| KopipeWindow::new(palette.clone(), target_window.clone(), window, cx))
            });

            cx.spawn(async move |cx| {
                if open_task.await.is_err() {
                    let _ = cx.update(|cx| {
                        let fallback_options = WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                None,
                                size(px(900.0), px(580.0)),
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
                            cx.new(|cx| {
                                KopipeWindow::new(
                                    fallback_palette.clone(),
                                    fallback_target.clone(),
                                    window,
                                    cx,
                                )
                            })
                        })
                        .detach_and_log_err(cx);
                    });
                }
            })
            .detach();
        });
}

fn load_initial_items() -> (DaemonStatus, Vec<HistoryItem>) {
    let sock = default_socket_path();
    let status = match send_request(&sock, &IpcRequest::Status) {
        Ok(IpcResponse::Status { paused: true, .. }) => DaemonStatus::Paused,
        Ok(IpcResponse::Status { paused: false, .. }) => DaemonStatus::Live,
        _ => DaemonStatus::Offline,
    };

    let query = HistoryQuery {
        limit: 500,
        ..Default::default()
    };

    if status != DaemonStatus::Offline
        && let Ok(IpcResponse::HistoryList { items }) =
            send_request(&sock, &IpcRequest::Search { query: query.clone() })
    {
        return (status, items);
    }

    let items = Store::open_default()
        .and_then(|s| s.search_history(&query))
        .unwrap_or_default();
    (status, items)
}

fn toggle_pin_backend(id: ulid::Ulid) -> Option<bool> {
    let sock = default_socket_path();
    if let Ok(IpcResponse::PinState { pinned }) =
        send_request(&sock, &IpcRequest::TogglePin { id })
    {
        return Some(pinned);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.toggle_pin(id).ok().flatten())
}

fn delete_item_backend(id: ulid::Ulid) {
    let sock = default_socket_path();
    if send_request(&sock, &IpcRequest::Delete { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.soft_delete(id);
    }
}

fn perform_paste_or_copy(
    item: &HistoryItem,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) {
    let sock = default_socket_path();
    let req = IpcRequest::PasteItem {
        id: item.id,
        strategy,
        target: target.clone(),
    };
    if matches!(send_request(&sock, &req), Ok(IpcResponse::Ok)) {
        return;
    }

    // Fallback when daemon is offline: write directly via wl-copy and paste via HyprlandBackend.
    let mut entries = BTreeMap::new();
    match item.kind {
        ContentKind::Image => {
            if let Some(hash) = item.blob_hash.as_deref()
                && let Ok(blobs) = BlobStore::open(kopipe_core::default_data_dir().join("blobs"))
                && let Ok(Some(bytes)) = blobs.get(hash)
            {
                let mime = item
                    .mime_types
                    .iter()
                    .find(|m| m.starts_with("image/"))
                    .cloned()
                    .unwrap_or_else(|| "image/png".to_string());
                entries.insert(mime, bytes);
            }
        }
        ContentKind::File => {
            if let Some(text) = item.text_content.as_deref() {
                entries.insert("text/uri-list".to_string(), text.as_bytes().to_vec());
            }
        }
        _ => {
            if let Some(text) = item.text_content.as_deref() {
                entries.insert(
                    "text/plain;charset=utf-8".to_string(),
                    text.as_bytes().to_vec(),
                );
            }
        }
    }
    if entries.is_empty() {
        return;
    }
    let _ = WaylandClipboardBackend.set_content(&ClipboardPayload { entries });
    if strategy != PasteStrategy::CopyOnly {
        let hypr = HyprlandBackend::new(KopipeConfig::default());
        let _ = hypr.paste_into(target.as_ref(), strategy);
    }
}

pub fn filter_history_items<'a>(
    items: &'a [HistoryItem],
    category: CategoryTab,
    query: &str,
) -> Vec<&'a HistoryItem> {
    let matcher = KopipeMatcher::new(query);
    let mut filtered: Vec<&HistoryItem> = items
        .iter()
        .filter(|item| category.matches(item) && matcher.matches_item(item))
        .collect();
    if !matcher.is_empty() {
        filtered.sort_by_key(|item| std::cmp::Reverse(matcher.score_item(item)));
    }
    filtered
}

fn compact_preview(item: &HistoryItem) -> String {
    let raw = item.text_content.as_deref().unwrap_or("[binary]");
    let single = raw.replace(['\n', '\r', '\t'], " ");
    let trimmed = single.trim();
    let mut out: String = trimmed.chars().take(42).collect();
    if trimmed.chars().count() > 42 {
        out.push_str("...");
    }
    out
}

fn parse_hex_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() == 6 {
        u32::from_str_radix(hex, 16).ok()
    } else if hex.len() == 8 {
        u32::from_str_radix(&hex[..6], 16).ok()
    } else {
        None
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn format_relative_time(now_ms: i64, then_ms: i64) -> String {
    let diff_secs = ((now_ms - then_ms) / 1000).max(0);
    if diff_secs < 10 {
        "just now".to_string()
    } else if diff_secs < 60 {
        format!("{diff_secs}s ago")
    } else if diff_secs < 3600 {
        format!("{}m ago", diff_secs / 60)
    } else if diff_secs < 86_400 {
        format!("{}h ago", diff_secs / 3600)
    } else {
        format!("{}d ago", diff_secs / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::{CategoryTab, filter_history_items, format_bytes, format_relative_time};
    use kopipe_core::{ContentKind, HistoryItem};
    use ulid::Ulid;

    fn sample_item(text: &str, kind: ContentKind, app: &str, pinned: bool) -> HistoryItem {
        HistoryItem {
            id: Ulid::new(),
            host_id: "host-1".to_string(),
            hostname: "omarchy".to_string(),
            source_app: Some(app.to_string()),
            source_title: None,
            kind,
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            text_content: Some(text.to_string()),
            blob_hash: None,
            byte_size: text.len() as u64,
            image_width: None,
            image_height: None,
            content_hash: format!("hash-{text}"),
            pinned,
            use_count: 0,
            created_at_ms: 1_000,
            last_used_at_ms: 1_000,
            updated_at_ms: 1_000,
            deleted_at_ms: None,
        }
    }

    #[test]
    fn filters_by_category_and_romaji_kanji_query() {
        let items = vec![
            sample_item("日本語の検索テスト", ContentKind::Text, "ghostty", true),
            sample_item("https://atuin.sh/", ContentKind::Url, "firefox", false),
            sample_item("#89B4FA", ContentKind::Color, "hyprpicker", false),
        ];

        assert_eq!(filter_history_items(&items, CategoryTab::All, "kensaku").len(), 1);
        assert_eq!(filter_history_items(&items, CategoryTab::All, "nihongo").len(), 1);
        assert_eq!(filter_history_items(&items, CategoryTab::Pinned, "").len(), 1);
        assert_eq!(filter_history_items(&items, CategoryTab::Links, "").len(), 1);
        assert_eq!(filter_history_items(&items, CategoryTab::Colors, "").len(), 1);
        assert_eq!(filter_history_items(&items, CategoryTab::Images, "").len(), 0);
    }

    #[test]
    fn formats_bytes_and_relative_time() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_relative_time(100_000, 95_000), "just now");
        assert_eq!(format_relative_time(100_000, 40_000), "1m ago");
    }
}
