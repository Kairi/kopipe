mod bundles;
mod chrome;
mod command_palette;
mod drafts;
mod drag_out;
mod emacs;
mod external_editor;
mod folders;
mod highlight;
mod history;
mod history_preview;
mod icons;
mod image_editor;
mod insert_history;
mod keybind_help;
mod link_preview;
mod motion;
mod popup;
mod reader_view;
mod selection;
mod simple_view;
mod settings_view;
mod tabs;
mod trash;
mod welcome;
#[cfg(test)]
mod ui_tests;

use backend::{DaemonStatus, load_initial_data};
pub use kopipe_app::CategoryTab;
use kopipe_app::{
    AppState, Destination, Draft, DraftKind, Enter, ListRows, Missing, OnMatch, Paste, Picked, PromptRoleFilter, SavedRow, SearchScope, TimelineEntry, TimelineSource, Undo, backend,
    display_text, excerpt, i18n, is_saved, row_title,
};
use drag_out::PictureDrag;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{
    Escape as InputEscape, Input, InputEvent, InputState, RopeExt, Textarea, TextareaState,
};
use gpui_kit::Edges;
use gpui_kit::component::*;
#[cfg(target_os = "linux")]
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image_editor::{ImageEditTool, ImageEditorState};
use kopipe_core::{
    ColorFormat, ContentKind, HistoryItem,
    ImageExportFormat, KopipeConfig, KopipeMatcher, PasteStrategy, PlaceholderKind,
    PopupLayoutDirection, Snippet, ThemePalette, UiConfig, UiLanguage,
    WindowContext, WindowContextBackend, expand_template, extract_custom_placeholders,
    is_first_guess, join_pinyin, parse_color,
};
use kopipe_ipc::{
    UiCommand, UiResponse, bind_ui_listener, default_ui_socket_path, handle_ui_connection,
    one_shot_socket_path, send_ui_command,
};
use kopipe_platform::{PlatformWindowBackend, shorten_display_dir};
use kopipe_store::now_ms;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use ulid::Ulid;

pub(crate) fn hex_alpha(hex: u32, alpha: f32) -> Rgba {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba((hex << 8) | a)
}

fn pin_icon(color: Rgba) -> impl IntoElement {
    icons::icon_glyph(icons::PIN, color)
}

gpui_kit::actions!(
    kopipe,
    [
        Quit,
        SelectNext,
        SelectPrev,
        PageDown,
        PageUp,
        ExtendSelectNext,
        ExtendSelectPrev,
        SelectRow,
        NextCategory,
        PrevCategory,
        CycleScope,
        TogglePin,
        DeleteSelected,
        ConfirmPurge,
        ConfirmDiscard,
        UndoDelete,
        EditSelected,
        InsertFromHistory,
        NewSnippet,
        SelectQuery,
        PickColor,
        OpenSettings,
        ToggleDetail,
        PrevFolder,
        NextFolder,
        MoveToFolder,
        ToggleCompactMode,
        ToggleExpandPreview,
        OpenReaderView,
        OpenCommandPalette,
        OpenSelectedUrl,
        PreviewLink,
        PasteSelected,
        CopyOnlySelected,
        ConfirmEditPaste,
        SaveOnly,
        QuickPaste1,
        QuickPaste2,
        QuickPaste3,
        QuickPaste4,
        QuickPaste5,
        QuickPaste6,
        QuickPaste7,
        QuickPaste8,
        QuickPaste9,
        SaveToFile,
        OpenExternalEditor,
        OneHandCycle,
        GrabScreenText,
        CreateBundle,
        OpenBundles,
        PromotePrompt,
        ImageToolCrop,
        ImageToolHighlight,
        ImageToolMosaic,
        ImageToolArrow,
        ImageToolText,
        ImageUndo,
        ImageRedo,
        ImageTextReady,
        SettingsStepPrev,
        SettingsStepNext,
        SettingsActivate,
        SettingsFocusSearch,
    ]
);

enum PlaceholderField {
    Text(Entity<InputState>),
    Choice {
        options: Vec<String>,
        selected: usize,
        focus: FocusHandle,
    },
}

impl Focusable for PlaceholderField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Text(input) => input.focus_handle(cx),
            Self::Choice { focus, .. } => focus.clone(),
        }
    }
}

enum RightPaneMode {
    Preview,
    InlineTextEdit {
        editor: Entity<TextareaState>,
    },
    InlineImageEdit(ImageEditorState),
    SnippetVariableForm {
        fields: Vec<PlaceholderField>,
        fields_scroll: ScrollHandle,
        _subs: Vec<Subscription>,
    },
    NewSnippetForm {
        folder_input: Entity<InputState>,
        title_input: Entity<InputState>,
        body_input: Entity<TextareaState>,
        image_blob_hash: Option<String>,
    },
    NewHistoryForm {
        body_input: Entity<TextareaState>,
    },
    NewSecretForm {
        label_input: Entity<InputState>,
        value_input: Entity<InputState>,
    },
}

#[derive(Debug, Clone)]
pub struct SecretApprovalPrompt {
    pub request_id: String,
    pub secret_id: Ulid,
    pub secret_label: String,
    pub masked_preview: String,
    pub requester: String,
    pub reason: Option<String>,
    pub close_after: bool,
}

pub struct KopipeWindow {
    app: AppState,
    pub(crate) palette: ThemePalette,
    pub(crate) preview_opacity: f32,
    pub(crate) preview_font_size: f32,
    pub(crate) preview_width: f32,
    pub(crate) preview_height: f32,
    ui_font: SharedString,
    search_input: Entity<InputState>,
    text_preview: Option<history_preview::TextPreview>,
    virtual_list: ListState,
    selection_bar: std::rc::Rc<motion::SelectionBar>,
    view_switched_at: Option<std::time::Instant>,
    shell_scan: Option<Task<()>>,
    pending_approval: Option<SecretApprovalPrompt>,
    daemon_status: DaemonStatus,
    recording_refresh: Option<Task<()>>,
    recording_refresh_pending: bool,
    changing_recording: bool,
    blobs_dir: PathBuf,
    right_mode: RightPaneMode,
    pending_discard: Option<drafts::DiscardPrompt>,
    insert_picker: Option<insert_history::Picker>,
    placement: Option<kopipe_core::PopupPlacement>,
    /// The last size this window was given.
    fitted_size: (f32, f32),
    /// Show the simple window whenever nothing needs more room.
    simple: bool,
    folder_scroll: ScrollHandle,
    resident: bool,
    pub(crate) settings_open: bool,
    pub(crate) settings_section: settings_view::SettingsSection,
    pub(crate) settings_focus_idx: usize,
    pub(crate) settings_focus: FocusHandle,
    pub(crate) settings_search_input: Entity<InputState>,
    pub(crate) settings_query: String,
    pub(crate) settings_search_idx: usize,
    settings_scroll: ScrollHandle,
    pub(crate) settings_draft: KopipeConfig,
    pub(crate) settings_status: Option<String>,
    compact_mode: bool,
    expanded_preview: bool,
    loading_pages: Vec<Ulid>,
    revealed_secret: Option<(Ulid, String)>,
    toast: Option<String>,
    undo: Option<Undo>,
    pending_purge: Option<trash::PurgePrompt>,
    image_lightbox: Option<PathBuf>,
    list_scroll: ScrollHandle,
    image_focus: FocusHandle,
    help_scroll: ScrollHandle,
    last_help_title: Option<&'static str>,
    ctrl_pressed: bool,
    ctrl_used_combo: bool,
    ctrl_hold_gen: u64,
    keybind_overlay_open: bool,
    keybind_overlay_pinned: bool,
    search_help_open: bool,
    /// A picture was dragged to another app. That moves the focus too, and more may follow.
    dragged_out: bool,
    /// Set for a popup that a shortcut opened. Until then its keys count as held.
    opening_until: Option<std::time::Instant>,
    keys_released_at: Option<std::time::Instant>,
    reader_view: Option<reader_view::ReaderState>,
    command_palette: Option<command_palette::CommandPaletteState>,
    recent_palette_commands: Vec<command_palette::PaletteCommandId>,
    bundle_view: Option<Entity<bundles::BundleView>>,
    _subscriptions: Vec<Subscription>,
}

/// Runs `follow` while an input method changes the text in `input`, and once when that ends.
/// The input sends `InputEvent::Change` only for text that someone has confirmed. In Korean,
/// the last syllable is not confirmed until the next one starts.
pub(crate) fn follow_composing<T: 'static>(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<T>,
    follow: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> Subscription {
    let mut composing = false;
    cx.observe_in(input, window, move |this, input, window, cx| {
        let before = std::mem::replace(&mut composing, input.read(cx).is_composing());
        if before || composing {
            follow(this, window, cx);
        }
    })
}

/// What to search for, also while an input method is composing. `searched` is the last search.
pub(crate) fn search_text(
    input: &Entity<InputState>,
    searched: &str,
    window: &mut Window,
    cx: &mut App,
) -> SharedString {
    input.update(cx, |input, cx| {
        let text = input.value();
        let Some(composing) = input.marked_text_range(window, cx) else { return text };
        let [start, end] = [composing.start, composing.end].map(|at| input.text().offset_utf16_to_offset(at));
        let composing = &text[start..end];
        if searched.strip_prefix(&text[..start]).is_some_and(|searched| is_first_guess(composing, searched)) {
            return searched.to_string().into();
        }
        format!("{}{}{}", &text[..start], join_pinyin(composing), &text[end..]).into()
    })
}

impl KopipeWindow {
    pub fn new(
        palette: ThemePalette,
        target_window: Option<WindowContext>,
        initial_tab: CategoryTab,
        layout_direction: PopupLayoutDirection,
        resident: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if !resident {
            thread::spawn(kopipe_core::warm_romaji_dictionary);
        }

        let config = KopipeConfig::load_or_default();
        let init_l10n = i18n::L10n(kopipe_core::UiLanguage::resolve(&config.ui.language));
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_l10n.pick("Search…", "検索…", "搜索…", "검색…"))
                .clean_on_escape()
        });
        let settings_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_l10n.pick(
                    "Search settings… (/)",
                    "設定を検索… (/)",
                    "搜索设置… (/)",
                    "설정 검색… (/)",
                ))
        });
        window.focus(&search_input.focus_handle(cx), cx);

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.app.one_hand_paste_armed = false;
                this.ctrl_pressed = false;
                this.cancel_ctrl_hold(cx);
                this.revealed_secret = None;
                this.app.pending_paste = None;
                if let Some(picker) = &mut this.insert_picker {
                    picker.insert_when_ready = false;
                }
                this.close_when_left(window, cx);
            } else {
                this.dragged_out = false;
                if this.app.items.is_empty() {
                    this.refresh_recording(cx);
                }
            }
        });
        let keystroke_sub = cx.observe_keystrokes(|this, event, _window, cx| {
            let selects = event.action.as_ref().is_some_and(|action| action.partial_eq(&SelectRow));
            if event.keystroke.key != "enter" && !selects {
                this.app.pending_paste = None;
            }
            this.cancel_ctrl_hold(cx);
        });

        let sub = cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if !this.switched_by_typed_space(window, cx) {
                        this.sync_search_input(window, cx);
                    }
                }
                // Enter and Shift+Enter propagate to the popup's paste and copy
                // bindings. Ctrl+Enter also has a dedicated restore action in Trash.
                InputEvent::PressEnter { secondary: true, .. }
                    if (this.app.category != CategoryTab::Trash || cx.platform_info().is_mac())
                        && matches!(this.right_mode, RightPaneMode::Preview) =>
                {
                    this.paste_selected(&PasteSelected, window, cx);
                }
                _ => {}
            },
        );
        let sub = Subscription::join(
            sub,
            follow_composing(&search_input, window, cx, |this, w, cx| this.sync_search_input(w, cx)),
        );
        let settings_search_sub = Subscription::join(
            cx.subscribe_in(
                &settings_search_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.sync_settings_search(window, cx);
                    }
                },
            ),
            follow_composing(&settings_search_input, window, cx, |this, w, cx| {
                this.sync_settings_search(w, cx);
            }),
        );

        cx.spawn(async move |this, cx| {
            let data = cx
                .background_executor()
                .spawn(async { load_initial_data() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.daemon_status = data.status;
                this.app.load_history(data.hostname, data.items, data.snippets);
                if this.recording_refresh_pending {
                    this.refresh_recording(cx);
                }
                this.refresh_history_search(cx);
                let steps = std::mem::take(&mut this.app.steps_before_load);
                if steps != 0 {
                    this.cycle_rows(steps, cx);
                }
                this.scroll_list_to_selected();
                this.finish_pending_paste(window, cx);
                cx.notify();
            });
        })
        .detach();
        let blobs_dir = kopipe_core::default_data_dir().join("blobs");
        let ui_font = Theme::global(cx).font_family.clone();

        // Scan recent files and shell history off the UI thread so the first frame paints immediately.
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async { backend::load_recent_files() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.app.load_files(files);
                this.run_work(cx);
                cx.notify();
            });
        })
        .detach();

        let shell_scan = Self::scan_commands(&config, cx);

        cx.spawn(async move |this, cx| {
            let secrets = cx
                .background_executor()
                .spawn(async { backend::load_secrets() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.app.load_secrets(secrets);
                this.run_work(cx);
                cx.notify();
            });
        })
        .detach();

        let palette = popup_palette(&config.theme.preset, palette, cx);
        let preview_opacity = config.theme.opacity.clamp(0.55, 1.0);
        let preview_font_size = config.ui.clamped_font_size();
        let preview_width = config.ui.clamped_width();
        let preview_height = config.ui.clamped_height();
        apply_font_size_to_window(preview_font_size, window, cx);
        let compact_mode = config.ui.compact_mode;
        let active_shell_cwd = detect_active_terminal_cwd(target_window.as_ref());
        let app = AppState::new(config.clone(), target_window, active_shell_cwd, initial_tab, layout_direction);
        let view_sub = cx.observe_in(&cx.entity(), window, |this, _, window, cx| this.fit_window(window, cx));
        let mut window_state = Self {
            simple: app.category == CategoryTab::All,
            app,
            palette,
            preview_opacity,
            preview_font_size,
            preview_width,
            preview_height,
            ui_font,
            search_input,
            text_preview: None,
            selection_bar: Default::default(),
            view_switched_at: None,
            virtual_list: ListState::new(
                0,
                if layout_direction.is_reversed() {
                    ListAlignment::Bottom
                } else {
                    ListAlignment::Top
                },
                px(80.),
            ),
            shell_scan,
            pending_approval: None,
            daemon_status: DaemonStatus::Offline,
            recording_refresh: None,
            recording_refresh_pending: false,
            changing_recording: false,
            blobs_dir,
            right_mode: RightPaneMode::Preview,
            pending_discard: None,
            insert_picker: None,
            placement: None,
            fitted_size: (0., 0.),
            folder_scroll: ScrollHandle::new(),
            resident,
            settings_draft: config,
            settings_open: false,
            settings_section: settings_view::SettingsSection::default(),
            settings_focus_idx: 0,
            settings_focus: cx.focus_handle(),
            settings_search_input,
            settings_query: String::new(),
            settings_search_idx: 0,
            settings_scroll: ScrollHandle::new(),
            settings_status: None,
            compact_mode,
            expanded_preview: false,
            loading_pages: Vec::new(),
            revealed_secret: None,
            // No timer: the path must stay readable.
            toast: external_editor::take_recovery_notice(),
            undo: None,
            pending_purge: None,
            image_lightbox: None,
            list_scroll: ScrollHandle::new(),
            image_focus: cx.focus_handle(),
            help_scroll: ScrollHandle::new(),
            last_help_title: None,
            ctrl_pressed: false,
            ctrl_used_combo: false,
            ctrl_hold_gen: 0,
            keybind_overlay_open: false,
            keybind_overlay_pinned: false,
            search_help_open: false,
            dragged_out: false,
            opening_until: None,
            keys_released_at: None,
            reader_view: None,
            command_palette: None,
            recent_palette_commands: Vec::new(),
            bundle_view: None,
            _subscriptions: vec![sub, settings_search_sub, keystroke_sub, activation_sub, view_sub],
        };
        window_state.fitted_size = window_state.view_size();
        window_state.scroll_list_to_selected();
        window_state
    }

    /// The languages write some characters in different shapes. The embedded font has the Japanese ones.
    // shortcut: simplified shapes for Taiwan and Hong Kong too, until the interface has texts for them.
    fn ui_font_fallbacks(&self) -> FontFallbacks {
        let chinese: &[&str] = match self.l10n().0 {
            UiLanguage::Zh => &["PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", "Source Han Sans SC"],
            _ => &[],
        };
        FontFallbacks::from_fonts(chinese.iter().chain(&[EMBEDDED_CJK_FONT_FAMILY]).map(|font| font.to_string()).collect())
    }

    pub(crate) fn l10n(&self) -> i18n::L10n {
        let raw = if self.settings_open {
            &self.settings_draft.ui.language
        } else {
            &self.app.config.ui.language
        };
        i18n::L10n(kopipe_core::UiLanguage::resolve(raw))
    }

    pub(crate) fn bg_alpha(&self) -> Rgba {
        let a = if self.preview_opacity >= 0.99 {
            1.0
        } else {
            (self.preview_opacity * 0.88).clamp(0.35, 0.94)
        };
        hex_alpha(self.palette.background, a)
    }

    pub(crate) fn surface_alpha(&self) -> Rgba {
        let a = if self.preview_opacity >= 0.99 {
            1.0
        } else {
            (self.preview_opacity * 0.30).clamp(0.12, 0.32)
        };
        hex_alpha(self.palette.surface, a)
    }

    pub(crate) fn inner_alpha(&self) -> Rgba {
        let a = if self.preview_opacity >= 0.99 {
            1.0
        } else {
            (self.preview_opacity * 0.24).clamp(0.10, 0.28)
        };
        hex_alpha(self.palette.background, a)
    }

    pub(crate) fn selection_alpha(&self) -> Rgba {
        let a = if self.preview_opacity >= 0.99 {
            1.0
        } else {
            (self.preview_opacity + 0.08).clamp(0.45, 0.95)
        };
        hex_alpha(self.palette.selection_bg, a)
    }

    pub(crate) fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.show_toast_with_undo(msg.into(), None, cx);
    }

    fn show_toast_with_undo(&mut self, message: String, undo: Option<Undo>, cx: &mut Context<Self>) {
        self.undo.clone_from(&undo);
        let duration_secs = if undo.is_none() { 2 } else { 4 };
        self.toast = Some(message.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(duration_secs))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.undo == undo && this.toast.as_deref() == Some(message.as_str()) {
                    this.toast = None;
                    this.undo = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_compact_mode(
        &mut self,
        _: &ToggleCompactMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_browsing() {
            return;
        }
        self.simple = false;
        self.compact_mode = !self.compact_mode;
        if self.compact_mode {
            self.expanded_preview = false;
        }
        let label = if self.compact_mode {
            self.l10n().pick("Compact mode ON", "1ペイン表示にしました", "已切换为单栏", "단일 창으로 바꿨습니다")
        } else {
            self.l10n().pick("2-pane mode ON", "2ペイン表示にしました", "已切换为双栏", "2단 보기로 바꿨습니다")
        };
        self.show_toast(label, cx);
    }

    fn toggle_expand_preview(
        &mut self,
        _: &ToggleExpandPreview,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_browsing() {
            return;
        }
        self.simple = false;
        self.expanded_preview = !self.expanded_preview;
        if self.expanded_preview {
            self.compact_mode = false;
        }
        self.show_toast(
            if self.expanded_preview {
                self.l10n().pick("Expanded preview ON", "プレビューを広げました", "已展开预览", "미리 보기를 넓혔습니다")
            } else {
                self.l10n().pick("2-pane mode ON", "2ペイン表示にしました", "已切换为双栏", "2단 보기로 바꿨습니다")
            },
            cx,
        );
    }

    fn open_selected_url(
        &mut self,
        _: &OpenSelectedUrl,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open || !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        self.open_links(&self.targets(), cx);
    }

    fn open_links(&mut self, rows: &[Picked], cx: &mut Context<Self>) {
        let urls: Vec<_> = rows.iter().filter_map(|row| row.url().map(str::to_owned)).collect();
        if !urls.is_empty() {
            backend::open_urls(urls);
            self.show_toast(self.l10n().pick("Opened URL in browser", "ブラウザで開きました", "已在浏览器中打开", "브라우저에서 열었습니다"), cx);
        }
    }

    pub(crate) fn set_preview_font_size(
        &mut self,
        font_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clamped = font_size.clamp(UiConfig::MIN_FONT_SIZE, UiConfig::MAX_FONT_SIZE);
        self.preview_font_size = clamped;
        apply_font_size_to_window(clamped, window, cx);
        cx.notify();
    }

    fn resize_popup(&self, width: f32, height: f32, window: &mut Window, cx: &App) {
        let (w, h) = if let Some(pos) = self.placement {
            let target = pos.resized(width, height);
            if kopipe_platform::move_popup(target) {
                (target.width, target.height)
            } else {
                // Windows and layer surfaces keep their top left corner until the next open.
                pos.fit_resize(width, height)
            }
        } else {
            let display = window.display(cx).map(|d| d.visible_bounds().size);
            fit_popup_size_to_display(width, height, display)
        };
        window.resize(size(px(w), px(h)));
    }

    pub(crate) fn set_preview_window_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        self.preview_width = width.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
        self.preview_height = height.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
        cx.notify();
    }

    fn scan_commands(config: &KopipeConfig, cx: &mut Context<Self>) -> Option<Task<()>> {
        let limit = config.sources.shell_history_limit;
        config.features.shell_history.then(|| {
            cx.spawn(async move |this, cx| {
                let commands = cx
                    .background_executor()
                    .spawn(async move { kopipe_platform::scan_shell_history(limit) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.app.load_commands(commands);
                    this.run_work(cx);
                    cx.notify();
                });
            })
        })
    }

    pub(crate) fn apply_config(
        &mut self,
        cfg: KopipeConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Saving also makes the daemon send the same settings back. Keep what was changed since.
        let edited = self.settings_open && self.settings_draft != self.app.config && self.settings_draft != cfg;
        if edited && cfg == self.app.config {
            return;
        }
        if edited {
            self.settings_status = Some(self.l10n().pick(
                "config.toml changed. Showing the settings from the file.",
                "config.toml が変更されたため、ファイルの設定を表示しています。",
                "config.toml 已更改，正在显示文件中的设置。",
                "config.toml이 변경되어 파일의 설정을 표시합니다.",
            ).into());
        }
        self.compact_mode = cfg.ui.compact_mode;
        self.preview_opacity = cfg.theme.opacity.clamp(0.55, 1.0);
        self.preview_font_size = cfg.ui.clamped_font_size();
        self.preview_width = cfg.ui.clamped_width();
        self.preview_height = cfg.ui.clamped_height();
        apply_font_size_to_window(self.preview_font_size, window, cx);
        self.palette = popup_palette(&cfg.theme.preset, kopipe_platform::load_platform_theme(), cx);
        if self.app.apply_config(cfg.clone()) {
            self.shell_scan = Self::scan_commands(&cfg, cx);
        }
        self.settings_draft = cfg;
        if let Some(bundle) = &self.bundle_view {
            bundle.update(cx, |bundle, cx| bundle.reload_config(self, cx));
        }
        self.run_work(cx);
    }

    pub(crate) fn close_settings_discard_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_open = false;
        self.settings_status = None;
        self.settings_clear_search(window, cx);
        self.preview_opacity = self.app.config.theme.opacity.clamp(0.55, 1.0);
        self.preview_font_size = self.app.config.ui.clamped_font_size();
        self.preview_width = self.app.config.ui.clamped_width();
        self.preview_height = self.app.config.ui.clamped_height();
        apply_font_size_to_window(self.preview_font_size, window, cx);
        self.palette = popup_palette(&self.app.config.theme.preset, kopipe_platform::load_platform_theme(), cx);
        let search_focus = self.search_input.focus_handle(cx);
        window.focus(&search_focus, cx);
        cx.notify();
    }

    fn toggle_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings_discard_preview(window, cx);
        } else {
            self.settings_draft = self.app.config.clone();
            self.settings_open = true;
            self.settings_status = None;
            self.settings_clear_search(window, cx);
            self.settings_select_section(self.settings_section, cx);
            let focus = self.settings_focus.clone();
            window.focus(&focus, cx);
        }
    }

    fn finish_paste(
        &mut self,
        write: backend::ClipboardResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = match write {
            Ok(local) => local,
            Err(err) => return self.show_toast(self.l10n().clipboard_error(err), cx),
        };
        self.app.picked.clear();
        if self.reader_view.is_some() {
            self.close_reader_view(window, cx);
        }
        let Some(shortcut) = local else {
            return self.close_popup(window, cx);
        };

        // A standalone UI sends its own paste key. Remove the popup first so
        // the target can regain focus and keep a one-shot process alive until
        // the platform has checked that target and sent the key.
        let quit_after_paste = !self.resident;
        if quit_after_paste {
            cx.set_quit_mode(QuitMode::Explicit);
        }
        window.remove_window();
        cx.spawn(async move |_, cx| {
            cx.background_executor().spawn(async move { shortcut.send() }).await;
            if quit_after_paste {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }

    fn show_copy_result(
        &mut self,
        write: backend::ClipboardResult,
        success: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        match write {
            Ok(_) => self.show_toast(success, cx),
            Err(err) => self.show_toast(self.l10n().clipboard_error(err), cx),
        }
    }

    fn close_popup(&self, window: &mut Window, cx: &mut Context<Self>) {
        emacs::clear_kill_buffer(cx);
        if self.resident {
            window.remove_window();
        } else {
            cx.quit();
        }
    }

    fn focused_editor_field(&self, window: &Window, cx: &App) -> Option<(emacs::EditorField, bool)> {
        match &self.right_mode {
            RightPaneMode::Preview => None,
            RightPaneMode::InlineTextEdit { editor }
                if editor.focus_handle(cx).is_focused(window) =>
            {
                Some((emacs::EditorField::Textarea(editor.clone()), false))
            }
            RightPaneMode::InlineImageEdit(state) => state
                .text_input
                .as_ref()
                .filter(|input| input.focus_handle(cx).is_focused(window))
                .map(|input| (emacs::EditorField::Input(input.clone()), false)),
            RightPaneMode::SnippetVariableForm { fields, .. } => fields.iter().find_map(|field| {
                let PlaceholderField::Text(input) = field else {
                    return None;
                };
                input
                    .focus_handle(cx)
                    .is_focused(window)
                    .then(|| (emacs::EditorField::Input(input.clone()), false))
            }),
            RightPaneMode::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
                ..
            } => {
                if folder_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(folder_input.clone()), false))
                } else if title_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(title_input.clone()), false))
                } else if body_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Textarea(body_input.clone()), false))
                } else {
                    None
                }
            }
            RightPaneMode::NewHistoryForm { body_input }
                if body_input.focus_handle(cx).is_focused(window) =>
            {
                Some((emacs::EditorField::Textarea(body_input.clone()), false))
            }
            RightPaneMode::NewSecretForm {
                label_input,
                value_input,
            } => {
                if label_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(label_input.clone()), false))
                } else if value_input.focus_handle(cx).is_focused(window) {
                    Some((emacs::EditorField::Input(value_input.clone()), true))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn decide_approval(&mut self, decision: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &self.pending_approval else { return };
        if backend::submit_secret_approval(prompt.request_id.clone(), decision).is_err() {
            let message = self.l10n().pick(
                "Could not send your decision. Please try again.",
                "回答を送信できませんでした。もう一度お試しください",
                "无法发送你的决定，请重试",
                "응답을 보내지 못했습니다. 다시 시도하세요",
            );
            return self.show_toast(message, cx);
        }
        let close = prompt.close_after && matches!(self.right_mode, RightPaneMode::Preview);
        self.pending_approval = None;
        if close {
            self.close_popup(window, cx);
        } else {
            cx.notify();
        }
    }

    fn list_scroll_child_index(&self, logical_idx: usize, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        let clamped = logical_idx.min(len - 1);
        if self.app.layout_direction.is_reversed() {
            // Child 0 is the selection bar and child 1 the flex-1 spacer that keeps short lists
            // hugging the bottom edge.
            Some(len - clamped + 1)
        } else {
            Some(clamped + 1)
        }
    }

    pub(crate) fn scroll_list_to_selected(&self) {
        self.scroll_list_to(self.app.selected_idx);
    }

    fn scroll_list_to(&self, idx: usize) {
        let len = self.app.visible_len();
        if len > kopipe_app::STATIC_ROWS {
            self.sync_virtual_list(idx, len);
        } else if let Some(child_idx) = self.list_scroll_child_index(idx, len) {
            self.list_scroll.scroll_to_item(child_idx);
        }
    }

    /// Paste what the state decided on, or show why it cannot.
    fn finish(&mut self, paste: Paste, strategy: PasteStrategy, window: &mut Window, cx: &mut Context<Self>) {
        match paste {
            Paste::Sent(write) => self.finish_paste(write, window, cx),
            Paste::NeedsFields(snippet) => self.ask_snippet_fields(snippet, strategy, window, cx),
            Paste::Blocked(problem) => self.show_toast(problem.message(self.l10n()), cx),
        }
    }

    fn quick_paste(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing()
            && !self.app.history_pending() && self.selection().is_empty()
        {
            self.activate_index(index, PasteStrategy::Auto, window, cx);
        }
    }

    fn click_row(
        &mut self,
        idx: usize,
        activate: bool,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers();
        let toggle = modifiers.control
            || (cfg!(target_os = "macos") && modifiers.platform)
            || !self.selection().is_empty();
        if !self.can_select() || !(toggle || modifiers.shift) {
            self.move_cursor(idx, cx);
            if activate {
                self.activate_index(idx, PasteStrategy::Auto, window, cx);
            }
            return;
        }
        if modifiers.shift {
            self.select_through(idx, cx);
        } else {
            self.toggle_row(idx, cx);
        }
        window.focus(&self.search_input.focus_handle(cx), cx);
    }

    fn activate_index(
        &mut self,
        index: usize,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.block_list_action(cx)
            && let Some(paste) = self.app.paste_index(index, strategy)
        {
            self.finish(paste, strategy, window, cx);
        }
    }

    // A popup shortcut can arrive before the input's Change notification.
    // Apply the edit once so that notification won't cancel the queued paste.
    fn sync_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = search_text(&self.search_input, &self.app.query, window, cx);
        if self.app.query != text.as_ref() {
            self.app.set_query(text.to_string());
            self.settle(cx);
        }
    }

    fn set_search_query_text(
        &mut self,
        new_query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app.set_query(new_query.clone());
        self.search_input.update(cx, |input, cx| {
            input.set_value(new_query, window, cx);
        });
        window.focus(&self.search_input.focus_handle(cx), cx);
        self.settle(cx);
    }

    fn ask_snippet_fields(
        &mut self,
        snippet: Snippet,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholders = extract_custom_placeholders(&snippet.body);
        let mut fields = Vec::with_capacity(placeholders.len());
        let mut subs = Vec::new();

        for ph in &placeholders {
            match &ph.kind {
                PlaceholderKind::Text { default_value } => {
                    let name = ph.name.clone();
                    let default_val = default_value.clone();
                    let entity = cx.new(|cx| {
                        let mut st = InputState::new(window, cx).placeholder(name);
                        if !default_val.is_empty() {
                            st = st.default_value(default_val);
                        }
                        st
                    });
                    let sub = cx.subscribe_in(
                        &entity,
                        window,
                        |this, _, event: &InputEvent, window, cx| match event {
                            InputEvent::Change => cx.notify(),
                            // Ctrl+Enter already submits through ConfirmEditPaste.
                            InputEvent::PressEnter { secondary, .. }
                                if !*secondary || cx.platform_info().is_mac() =>
                            {
                                this.submit_snippet_form(window, cx);
                            }
                            _ => {}
                        },
                    );
                    subs.push(sub);
                    fields.push(PlaceholderField::Text(entity));
                }
                PlaceholderKind::Choice { options } => {
                    fields.push(PlaceholderField::Choice {
                        options: options.clone(),
                        selected: 0,
                        focus: cx.focus_handle(),
                    });
                }
            }
        }

        window.focus(&fields[0].focus_handle(cx), cx);

        let form = RightPaneMode::SnippetVariableForm { fields, fields_scroll: ScrollHandle::new(), _subs: subs };
        self.open_form(self.app.category, DraftKind::Fields { snippet, placeholders, strategy }, form, cx);
    }

    fn step_snippet_choice(&mut self, idx: usize, delta: isize, cx: &mut Context<Self>) {
        if let RightPaneMode::SnippetVariableForm { fields, .. } = &mut self.right_mode
            && let Some(PlaceholderField::Choice { options, selected, .. }) = fields.get_mut(idx)
        {
            *selected = (*selected as isize + delta).rem_euclid(options.len() as isize) as usize;
            cx.notify();
        }
    }

    fn collect_snippet_form_values(&self, cx: &App) -> BTreeMap<String, String> {
        let Some(Draft { kind: DraftKind::Fields { placeholders, .. }, .. }) = &self.app.draft else {
            return BTreeMap::new();
        };
        let texts = self.right_mode.texts(cx);
        placeholders.iter().map(|field| field.name.clone()).zip(texts.iter().map(Rope::to_string)).collect()
    }

    fn submit_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Draft { kind: DraftKind::Fields { snippet, strategy, .. }, .. }) = &self.app.draft {
            let write = self.app.paste_snippet(snippet, &self.collect_snippet_form_values(cx), *strategy);
            self.finish_paste(write, window, cx);
        }
    }

    fn open_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Shell) {
            return;
        }
        if self.app.category == CategoryTab::Files {
            if !self.app.config.features.image_editor {
                self.show_toast(self.l10n().pick("Image editor disabled in settings", "画像エディターは設定でオフになっています", "图片编辑器已在设置中关闭", "설정에서 이미지 편집기가 꺼져 있습니다"), cx);
                return;
            }
            let visible = self.app.visible_recent_files();
            let Some(file) = visible
                .get(self.app.selected_idx.min(visible.len().saturating_sub(1)))
                .copied()
            else {
                return;
            };
            if file.is_image
                && let Ok(bytes) = std::fs::read(&file.path)
                && let Ok(state) = ImageEditorState::from_bytes(bytes)
            {
                self.open_form(self.app.category, DraftKind::Picture, RightPaneMode::InlineImageEdit(state), cx);
                window.focus(&self.image_focus, cx);
                cx.notify();
            }
            return;
        }
        let visible = self.app.visible_history();
        let Some(item) = visible
            .get(self.app.selected_idx.min(visible.len().saturating_sub(1)))
            .copied()
        else {
            return;
        };
        if item.kind == ContentKind::Image {
            if !self.app.config.features.image_editor {
                self.show_toast(self.l10n().pick("Image editor disabled in settings", "画像エディターは設定でオフになっています", "图片编辑器已在设置中关闭", "설정에서 이미지 편집기가 꺼져 있습니다"), cx);
                return;
            }
            if let Some(hash) = item.blob_hash.as_deref()
                && let Ok(bytes) = std::fs::read(self.blob_path_for(hash))
                && let Ok(state) = ImageEditorState::from_bytes(bytes)
            {
                self.open_form(self.app.category, DraftKind::Picture, RightPaneMode::InlineImageEdit(state), cx);
                window.focus(&self.image_focus, cx);
                cx.notify();
            }
            return;
        }
        let initial = item.text_content.clone().unwrap_or_default();
        let kind = DraftKind::Clip { id: item.id, saved_hash: item.content_hash.clone() };
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(initial));
        editor.update(cx, |state, cx| {
            let text = state.text();
            state.set_cursor_position(text.offset_to_position(text.len()), window, cx);
        });
        window.focus(&editor.focus_handle(cx), cx);
        self.open_form(self.app.category, kind, RightPaneMode::InlineTextEdit { editor }, cx);
    }

    fn switch_to_tab(&mut self, tab: CategoryTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.app.visible_tabs().contains(&tab) {
            return;
        }
        if self.ask_discard(Destination::Tab(tab), window, cx) {
            return;
        }
        self.simple = false;
        self.app.show_tab(tab);
        self.settle(cx);
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.exit_right_mode(window, cx);
        }
    }

    fn save_current_to_file(&mut self, cx: &mut Context<Self>) {
        self.save_to_file(&self.targets(), cx);
    }

    fn save_to_file(&mut self, rows: &[Picked], cx: &mut Context<Self>) {
        let dir = self.app.config.ui.resolved_export_dir();
        let saved = match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                kopipe_core::export_text_to_dir(&dir, &editor.read(cx).value()).map(|path| vec![path])
            }
            RightPaneMode::InlineImageEdit(state) => state.export_to_dir(&dir).map(|path| vec![path]),
            _ => rows.iter().filter_map(|row| self.export_row(row, &dir)).collect::<anyhow::Result<Vec<_>>>(),
        };
        let t = self.l10n();
        match saved {
            Ok(paths) => {
                let place = match paths.as_slice() {
                    [] => return,
                    [path] => path.as_path(),
                    _ => dir.as_path(),
                };
                let display = place.display().to_string();
                let short = if let Some(home) = kopipe_core::user_home_dir()
                    && let Some(rest) = display.strip_prefix(&home.display().to_string())
                {
                    format!("~{rest}")
                } else {
                    display
                };
                let message = format!("{} {short}", t.pick("Saved to", "保存しました:", "已保存到", "저장 위치:"));
                self.show_toast(done_of(&message, paths.len(), paths.len()), cx);
            }
            Err(err) => {
                self.show_toast(format!("{}: {err}", t.pick("Export failed", "保存できませんでした", "导出失败", "내보내지 못했습니다")), cx);
            }
        }
    }

    fn export_row(&self, row: &Picked, dir: &std::path::Path) -> Option<anyhow::Result<PathBuf>> {
        let item = match row {
            Picked::Clip(item) => item,
            Picked::Snippet(snippet) => {
                if let Some(hash) = snippet.image_blob_hash.as_deref() {
                    let bytes = std::fs::read(self.blob_path_for(hash)).map_err(Into::into);
                    return Some(bytes.and_then(|bytes| kopipe_core::export_bytes_to_dir(dir, "png", &bytes)));
                }
                return Some(kopipe_core::export_text_to_dir(dir, &snippet.body));
            }
            Picked::Command(entry) => return Some(kopipe_core::export_text_to_dir(dir, &entry.command)),
            Picked::File(_) => return None,
        };
        let Some(hash) = item.blob_hash.as_deref() else {
            return Some(kopipe_core::export_text_to_dir(dir, item.text_content.as_deref().unwrap_or("")));
        };
        let ext = if item.mime_types.iter().any(|m| m.contains("jpeg")) {
            "jpg"
        } else if item.mime_types.iter().any(|m| m.contains("webp")) {
            "webp"
        } else {
            "png"
        };
        let bytes = std::fs::read(self.blob_path_for(hash)).map_err(Into::into);
        Some(bytes.and_then(|bytes| kopipe_core::export_bytes_to_dir(dir, ext, &bytes)))
    }

    fn open_form(&mut self, tab: CategoryTab, kind: DraftKind, form: RightPaneMode, cx: &mut Context<Self>) {
        let initial = form.texts(cx).iter().map(Rope::to_string).collect();
        self.app.open_draft(tab, Draft::new(kind, initial));
        self.right_mode = form;
        self.settle(cx);
    }

    fn open_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::Snippet, window, cx) {
            return;
        }
        let folder = self.app.open_folder_name();
        self.open_new_snippet_prefilled(CategoryTab::Snippets, &folder, "", "", window, cx);
    }

    fn open_new_snippet_prefilled(
        &mut self,
        source_tab: CategoryTab,
        folder: &str,
        title: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_new_snippet_with_image(source_tab, folder, (title, body), None, window, cx);
    }

    fn open_new_snippet_with_image(
        &mut self,
        source_tab: CategoryTab,
        folder: &str,
        (title, body): (&str, &str),
        image_blob_hash: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.l10n();
        let folder_val = folder.to_string();
        let title_val = title.to_string();
        let body_val = body.to_string();
        let is_image = image_blob_hash.is_some();
        let folder_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t.pick("Folder", "フォルダー", "文件夹", "폴더"))
                .default_value(folder_val)
        });
        let title_input = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder(t.pick("Title", "タイトル", "标题", "제목"));
            if title_val.is_empty() {
                s
            } else {
                s.default_value(title_val)
            }
        });
        let body_input = cx.new(|cx| {
            let placeholder = if is_image {
                t.pick(
                    "Optional note or keywords for search",
                    "メモや検索用キーワード（任意）",
                    "可选备注或搜索关键词",
                    "선택 메모 또는 검색 키워드",
                )
            } else {
                t.pick(
                    "Text, e.g. Hello {{name}}",
                    "本文（例　{{name}} さん、こんにちは）",
                    "正文，例如 {{name}}，你好",
                    "본문 (예시　{{name}}님 안녕하세요)",
                )
            };
            let s = TextareaState::new(window, cx).placeholder(placeholder);
            if body_val.is_empty() {
                s
            } else {
                s.default_value(body_val)
            }
        });
        window.focus(&title_input.focus_handle(cx), cx);
        self.compact_mode = false;
        let form = RightPaneMode::NewSnippetForm {
            folder_input,
            title_input,
            body_input,
            image_blob_hash,
        };
        self.open_form(source_tab, DraftKind::Snippet, form, cx);
    }

    fn save_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::NewSnippetForm {
            folder_input,
            title_input,
            body_input,
            image_blob_hash,
        } = &self.right_mode
        else {
            return;
        };
        let value = |input: &Entity<InputState>| input.read(cx).value();
        let (folder, title, body, image_blob_hash) = (
            value(folder_input),
            value(title_input),
            body_input.read(cx).value(),
            image_blob_hash.clone(),
        );
        match self.app.save_snippet_with_image(&folder, &title, &body, image_blob_hash) {
            Err(missing) => {
                let input = if missing == Missing::Title {
                    title_input.focus_handle(cx)
                } else {
                    body_input.focus_handle(cx)
                };
                self.ask_missing(missing, input, window, cx);
            }
            Ok(saved) => {
                let t = self.l10n();
                self.close_saved(saved, window, cx);
                self.show_toast(if saved.is_some() {
                    t.pick("Snippet saved", "スニペットを保存しました", "已保存片段", "스니펫을 저장했습니다")
                } else {
                    t.pick(
                        "Couldn’t confirm the save. Check Snippets.",
                        "保存を確認できません。スニペットを確認してください",
                        "无法确认保存。请检查片段列表", "저장 여부를 확인할 수 없습니다. 스니펫을 확인하세요",
                    )
                }, cx);
            }
        }
    }

    fn ask_missing(&mut self, missing: Missing, input: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&input, cx);
        let t = self.l10n();
        self.show_toast(match missing {
            Missing::Title => t.pick("Enter a title", "タイトルを入力してください", "请输入标题", "제목을 입력하세요"),
            Missing::Body => t.pick(
                "Enter the snippet text", "本文を入力してください", "请输入片段正文", "스니펫 본문을 입력하세요",
            ),
            Missing::Label => t.pick("Enter a label", "名前を入力してください", "请输入名称", "이름을 입력하세요"),
            Missing::Value => t.pick(
                "Enter a secret value", "シークレットの値を入力してください", "请输入密钥值", "시크릿 값을 입력하세요",
            ),
        }, cx);
    }

    /// Goes back to the list, on the row that was saved. The form stays if nothing was.
    fn close_saved(&mut self, saved: Option<SavedRow>, window: &mut Window, cx: &mut Context<Self>) {
        match saved {
            None => return,
            Some(None) => self.set_search_query_text(String::new(), window, cx),
            Some(Some(_)) => self.run_work(cx),
        }
        self.exit_right_mode(window, cx);
    }

    fn open_new_history_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_history_draft(self.app.query.trim().to_string(), window, cx);
    }

    fn open_history_draft(&mut self, initial: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::History, window, cx) {
            return;
        }
        let placeholder = self.l10n().pick(
            "Type text, a URL, code or a color. Press Enter for a new line.",
            "文章や URL、コード、色を入力できます。Enter で改行します。",
            "输入文字、网址、代码或颜色。按 Enter 换行。",
            "텍스트, URL, 코드 또는 색상을 입력하세요. Enter로 줄을 바꿉니다.",
        );
        let body_input = cx.new(|cx| {
            let s = TextareaState::new(window, cx).placeholder(placeholder);
            if initial.is_empty() {
                s
            } else {
                s.default_value(initial)
            }
        });
        window.focus(&body_input.focus_handle(cx), cx);
        self.compact_mode = false;
        self.open_form(self.app.category, DraftKind::Text, RightPaneMode::NewHistoryForm { body_input }, cx);
    }

    fn save_new_history_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::NewHistoryForm { body_input } = &self.right_mode else {
            return;
        };
        let body = body_input.read(cx).value().to_string();
        match self.app.save_text(body) {
            Ok(row) => self.close_saved(Some(row), window, cx),
            Err(err) => return self.history_save_failed(err, cx),
        }
        let t = self.l10n();
        let message = if self.app.category == CategoryTab::Later {
            t.pick("Saved for later", "「後で貼る」に保存しました", "已保存至稍后粘贴", "나중에 붙여넣기에 저장했습니다")
        } else {
            t.pick("Prompt saved", "プロンプトを保存しました", "已保存提示词", "프롬프트 저장됨")
        };
        self.show_toast(message, cx);
    }

    fn save_inline_text_edit(&mut self, paste: bool, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::InlineTextEdit { editor } = &self.right_mode else {
            return;
        };
        let text = editor.read(cx).value().to_string();
        if let Err(err) = self.app.save_edit(text.clone()) {
            return self.history_save_failed(err, cx);
        }
        self.settle(cx);
        if !paste {
            self.exit_right_mode(window, cx);
            self.show_toast(self.l10n().pick("Saved", "保存しました", "已保存", "저장했습니다"), cx);
            return;
        }
        let write = backend::paste_text(text, PasteStrategy::Auto, self.app.target_window.clone());
        if let Err(err) = write {
            let t = self.l10n();
            let saved = t.pick("Saved. ", "保存しました。", "已保存。", "저장했습니다. ");
            self.show_toast(format!("{saved}{}", t.clipboard_error(err)), cx);
            return;
        }
        self.finish_paste(write, window, cx);
    }

    fn history_save_failed(&mut self, err: backend::HistorySaveError, cx: &mut Context<Self>) {
        use backend::HistorySaveError::*;
        let t = self.l10n();
        let message = match err {
            Changed => t.pick(
                "This item changed elsewhere. Your edit is still here.",
                "別の画面で変更されたため、上書きしませんでした。編集中の文章は残っています",
                "此项已在别处更改，当前编辑内容已保留。",
                "다른 곳에서 변경된 항목입니다. 작성 중인 글은 그대로 유지됩니다.",
            ),
            Empty => t.pick(
                "Enter text to save", "保存する内容を入力してください",
                "请输入要保存的内容", "저장할 내용을 입력하세요",
            ),
            BundleReference => t.pick(
                "Remove the shared bundle reference before saving",
                "共有バンドルの参照を削除してから保存してください",
                "请先移除共享上下文包引用再保存",
                "공유 번들 참조를 지운 후 저장하세요",
            ),
            Sensitive => t.pick(
                "Possible secret. Save it in Keyring.",
                "機密情報の可能性があります。シークレットタブをご利用ください",
                "可能含有机密信息，请改用密钥标签页",
                "민감한 정보일 수 있습니다. 시크릿 탭을 사용하세요",
            ),
            Excluded => t.pick(
                "Privacy settings exclude this source from History",
                "プライバシー設定で記録対象外のコピー元です",
                "隐私设置已禁止记录此来源",
                "개인정보 설정에서 제외한 출처입니다",
            ),
            Unavailable => t.pick(
                "Could not save. Please try again.",
                "保存できませんでした。もう一度お試しください",
                "无法保存到历史记录，请重试",
                "기록에 저장하지 못했습니다. 다시 시도하세요",
            ),
        };
        self.show_toast(message, cx);
    }

    fn open_new_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::Secret, window, cx) {
            return;
        }
        let t = self.l10n();
        let label_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.pick(
                "Label (visible in lists)", "名前（一覧に表示されます）",
                "名称（在列表中可见）", "이름 (목록에 표시됩니다)",
            ))
        });
        let value_input = cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(t.pick(
                "Secret value", "シークレットの値", "密钥值", "시크릿 값",
            ))
        });
        window.focus(&label_input.focus_handle(cx), cx);
        self.compact_mode = false;
        let form = RightPaneMode::NewSecretForm { label_input, value_input };
        self.open_form(CategoryTab::Secrets, DraftKind::Secret, form, cx);
    }

    fn save_new_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::NewSecretForm { label_input, value_input } = &self.right_mode else {
            return;
        };
        let (label, value) = (label_input.read(cx).value(), value_input.read(cx).value());
        match self.app.save_secret(&label, &value) {
            Err(missing) => {
                let input = if missing == Missing::Label { label_input } else { value_input }.focus_handle(cx);
                self.ask_missing(missing, input, window, cx);
            }
            Ok(saved) => {
                if saved.is_some() {
                    self.revealed_secret = None;
                }
                self.close_saved(saved, window, cx);
                let t = self.l10n();
                self.show_toast(if saved.is_some() {
                    t.pick("Saved to Vault", "シークレットに保存しました", "已保存到保险库", "볼트에 저장했습니다")
                } else {
                    t.pick(
                        "Couldn’t confirm the save. Check the Vault.",
                        "保存を確認できません。シークレットを確認してください",
                        "无法确认保存。请检查保险库", "저장 여부를 확인할 수 없습니다. 볼트를 확인하세요",
                    )
                }, cx);
            }
        }
    }

    fn exit_right_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_picker = None;
        self.app.close_draft();
        self.right_mode = RightPaneMode::Preview;
        window.focus(&self.search_input.focus_handle(cx), cx);
        cx.notify();
    }

    fn activate_selected(
        &mut self,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_list_action(cx) {
            return;
        }
        match self.app.enter(strategy, !self.shows_one_row()) {
            Enter::Nothing => {}
            Enter::Selection => self.finish(self.app.paste_selection(strategy), strategy, window, cx),
            Enter::Row(index) => self.activate_index(index, strategy, window, cx),
        }
    }

    fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.move_palette_selection(1, cx);
            return;
        }
        if let Some(reader) = &mut self.reader_view {
            reader.move_line(1);
            cx.notify();
            return;
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_move_search(1, cx);
            } else {
                self.settings_move_item(1, cx);
            }
            return;
        }
        if !self.is_browsing() {
            return;
        }
        self.move_selection(1, cx);
    }

    fn move_page(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.move_palette_selection(if step > 0 { 8 } else { -8 }, cx);
        } else if self.is_browsing() {
            self.app.move_page(step);
            self.settle(cx);
        } else {
            cx.propagate();
        }
    }

    fn select_prev(&mut self, _: &SelectPrev, _window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.move_palette_selection(-1, cx);
            return;
        }
        if let Some(reader) = &mut self.reader_view {
            reader.move_line(-1);
            cx.notify();
            return;
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_move_search(-1, cx);
            } else {
                self.settings_move_item(-1, cx);
            }
            return;
        }
        if !self.is_browsing() {
            return;
        }
        self.move_selection(-1, cx);
    }

    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        self.app.move_selection(step, self.is_simple());
        self.settle(cx);
    }

    fn next_category(&mut self, _: &NextCategory, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_clear_search(window, cx);
            self.settings_move_section(1, cx);
            let focus = self.settings_focus.clone();
            window.focus(&focus, cx);
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.right_mode.cycle_field(false, window, cx);
            return;
        }
        if !self.is_covered() {
            if self.is_simple() {
                self.switch_view(cx);
                return;
            }
            self.simple = false;
            self.app.step_tab(true);
            self.settle(cx);
        }
    }

    fn prev_category(&mut self, _: &PrevCategory, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_clear_search(window, cx);
            self.settings_move_section(-1, cx);
            let focus = self.settings_focus.clone();
            window.focus(&focus, cx);
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.right_mode.cycle_field(true, window, cx);
            return;
        }
        if !self.is_covered() {
            self.simple = false;
            self.app.step_tab(false);
            self.settle(cx);
        }
    }

    fn cycle_scope(&mut self, _: &CycleScope, _window: &mut Window, cx: &mut Context<Self>) {
        if self.app.category == CategoryTab::Later || !self.is_browsing() {
            return;
        }
        self.app.show_scope(self.app.scope.next());
        self.settle(cx);
    }

    fn toggle_pin(&mut self, _: &TogglePin, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.save_settings_draft(window, cx);
            return;
        }
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { .. } => {
                self.save_inline_text_edit(true, window, cx);
                return;
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                let write = backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.app.target_window.clone(),
                    true,
                );
                self.finish_paste(write, window, cx);
                return;
            }
            RightPaneMode::NewSnippetForm { .. } => {
                self.save_new_snippet_form(window, cx);
                return;
            }
            RightPaneMode::NewHistoryForm { .. } => {
                self.save_new_history_form(window, cx);
                return;
            }
            RightPaneMode::NewSecretForm { .. } => {
                self.save_new_secret_form(window, cx);
                return;
            }
            RightPaneMode::SnippetVariableForm { .. } => {
                self.submit_snippet_form(window, cx);
                return;
            }
            RightPaneMode::Preview => {}
        }

        match self.app.category {
            CategoryTab::Trash => return,
            CategoryTab::Secrets => self.app.toggle_secret_pin(),
            _ => self.app.toggle_pins(&self.targets()),
        }
        self.settle(cx);
    }

    fn delete_selected(
        &mut self,
        _: &DeleteSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.right_mode, RightPaneMode::Preview)
            || self.pending_approval.is_some()
            || self.settings_open
            || self.command_palette.is_some()
            || self.reader_view.is_some()
            || self.image_lightbox.is_some()
            || self.pending_purge.is_some()
        {
            return;
        }
        if self.app.category == CategoryTab::Secrets {
            if let Some(secret) = self.app.visible_secrets().get(self.app.selected_idx) {
                let target = trash::PurgeTarget::Secret {
                    id: secret.id,
                    label: secret.label.clone(),
                };
                self.ask_purge(target, window, cx);
            }
            return;
        }
        let mut rows = self.targets();
        if matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Trash) {
            if !rows.is_empty() {
                self.ask_purge(trash::PurgeTarget::Rows(rows), window, cx);
            }
            return;
        }
        rows.retain(|row| row.clip().is_some());
        if !rows.is_empty() {
            self.move_to_trash(rows, cx);
        }
    }

    fn move_to_trash(&mut self, rows: Vec<Picked>, cx: &mut Context<Self>) {
        let t = self.l10n();
        let ids = self.app.move_to_trash(&rows);
        if ids.is_empty() {
            self.show_toast(t.pick(
                "Could not move to Bin", "ゴミ箱に移動できませんでした",
                "无法移至回收站", "휴지통으로 이동하지 못했습니다",
            ), cx);
            return;
        }
        let done = t.pick("Moved to Bin", "ゴミ箱に移動しました", "已移至回收站", "휴지통으로 이동했습니다");
        self.show_toast_with_undo(done_of(done, ids.len(), rows.len()), Some(Undo::Trash(ids)), cx);
        self.settle(cx);
    }

    fn restore_trashed(&mut self, ids: Vec<Ulid>, cx: &mut Context<Self>) {
        let t = self.l10n();
        match self.app.restore_trashed(ids) {
            (0, 0) => {}
            (0, _) => {
                let msg = t.pick("Could not restore", "復元できませんでした", "无法恢复", "복원하지 못했습니다");
                self.show_toast_with_undo(msg.into(), self.undo.clone(), cx);
            }
            (restored, total) => {
                let done = t.pick("Restored from Bin", "復元しました", "已从回收站恢复", "휴지통에서 복원했습니다");
                self.show_toast(done_of(done, restored, total), cx);
                self.settle(cx);
            }
        }
    }

    fn edit_selected(&mut self, _: &EditSelected, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            self.open_inline_edit(window, cx);
        }
    }

    fn new_snippet_action(&mut self, _: &NewSnippet, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            match self.app.category {
                CategoryTab::Snippets => self.open_new_snippet_form(window, cx),
                CategoryTab::Secrets => self.open_new_secret_form(window, cx),
                _ => self.open_new_history_form(window, cx),
            }
        }
    }

    fn pick_color_action(&mut self, _: &PickColor, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            backend::spawn_color_picker_and_reopen();
            self.close_popup(window, cx);
        }
    }

    fn grab_screen_text_action(
        &mut self,
        _: &GrabScreenText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_browsing() {
            backend::spawn_unselectable_text_grabber();
            self.close_popup(window, cx);
        }
    }

    fn one_hand_cycle(&mut self, _: &OneHandCycle, _window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_rows(1, cx);
    }

    fn cycle_rows(&mut self, step: isize, cx: &mut Context<Self>) {
        if !self.is_browsing() {
            return;
        }
        self.app.cycle_rows(step);
        self.settle(cx);
    }


    fn promote_prompt_action(
        &mut self,
        _: &PromotePrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.promote_to_snippet(&self.targets(), window, cx);
    }

    fn promote_to_snippet(&mut self, rows: &[Picked], window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_browsing() {
            return;
        }
        let Some(clip) = rows.iter().find_map(Picked::clip) else {
            return;
        };
        let text = if rows.len() > 1 { self.app.selected_text() } else { clip.text_content.clone() };
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            self.show_toast(self.l10n().pick("Selected item has no text to promote", "テキストがないためスニペットにできません", "所选项目没有可转换的文本", "스니펫으로 만들 텍스트가 없습니다"), cx);
            return;
        };
        let (title, tpl) = kopipe_core::promote_prompt_to_snippet_template(&text);
        self.open_new_snippet_prefilled(self.app.category, "Prompts", &title, &tpl, window, cx);
        self.show_toast(self.l10n().pick("Extracted {{placeholders}} — review & save snippet", "{{変数}} を抽出しました。確認して保存してください", "已提取 {{变量}}，请检查后保存", "{{변수}}를 추출했습니다. 확인 후 저장하세요"), cx);
    }

    fn save_edit_label(&self) -> &'static str {
        let t = self.l10n();
        if self.app.default_copies() {
            t.pick("Save and copy", "保存してコピー", "保存并复制", "저장하고 복사")
        } else {
            t.save_and_paste_btn()
        }
    }

    fn paste_once_label(&self) -> &'static str {
        if self.app.default_copies() {
            self.l10n().pick("Copy once", "今回だけコピー", "仅复制一次", "한 번만 복사")
        } else {
            self.l10n().paste_edited_btn()
        }
    }

    fn paste_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                let text = editor.read(cx).value().to_string();
                let write = backend::paste_text(text, PasteStrategy::Auto, self.app.target_window.clone());
                self.finish_paste(write, window, cx);
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                let write = backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.app.target_window.clone(),
                    false,
                );
                self.finish_paste(write, window, cx);
            }
            _ => {}
        }
    }

    fn confirm_edit_paste(
        &mut self,
        _: &ConfirmEditPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { .. } | RightPaneMode::InlineImageEdit(_) => {
                if !self.ask_discard(Destination::PasteOnce, window, cx) {
                    self.paste_edited(window, cx);
                }
            }
            RightPaneMode::SnippetVariableForm { .. } => {
                self.submit_snippet_form(window, cx);
            }
            RightPaneMode::NewSnippetForm { .. } => {
                self.save_new_snippet_form(window, cx);
            }
            RightPaneMode::NewHistoryForm { .. } => {
                self.save_new_history_form(window, cx);
            }
            RightPaneMode::NewSecretForm { .. } => {
                self.save_new_secret_form(window, cx);
            }
            RightPaneMode::Preview => {
                if self.app.category == CategoryTab::Trash
                    && self.pending_approval.is_none()
                    && !self.settings_open
                    && self.command_palette.is_none()
                    && self.reader_view.is_none()
                    && self.image_lightbox.is_none()
                {
                    let ids = self.targets().iter().filter_map(|row| Some(row.clip()?.id)).collect();
                    self.restore_trashed(ids, cx);
                }
            }
        }
    }

    fn paste_selected(&mut self, _: &PasteSelected, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.execute_selected_palette_command(window, cx);
            return;
        }
        if let Some(reader) = &self.reader_view {
            if reader.search_open && reader.search_input.focus_handle(cx).is_focused(window) {
                let rf = reader.focus.clone();
                window.focus(&rf, cx);
                cx.notify();
                return;
            }
            let text = reader.text.clone();
            let target = self.app.target_window.clone();
            let write = backend::paste_text(text, PasteStrategy::Auto, target);
            self.finish_paste(write, window, cx);
            return;
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_jump_selected_search(window, cx);
            } else {
                self.settings_activate_focused_item(window, cx);
            }
            return;
        }
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.sync_search_input(window, cx);
            self.activate_selected(PasteStrategy::Auto, window, cx);
        }
    }

    fn copy_only_selected(
        &mut self,
        _: &CopyOnlySelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_palette.is_some() {
            return;
        }
        if self.reader_view.is_some() {
            self.copy_reader_text(cx);
            return;
        }
        if self.is_browsing() {
            self.sync_search_input(window, cx);
            self.activate_selected(PasteStrategy::CopyOnly, window, cx);
        }
    }

    fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keybind_overlay_open {
            self.close_keybind_help(cx);
        } else if self.image_lightbox.is_some() {
            self.image_lightbox = None;
            cx.notify();
        } else if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
        } else if let Some(reader) = &mut self.reader_view {
            if reader.search_open {
                reader.search_open = false;
                let rf = reader.focus.clone();
                window.focus(&rf, cx);
                cx.notify();
            } else {
                self.close_reader_view(window, cx);
            }
        } else if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                self.settings_clear_search(window, cx);
                let focus = self.settings_focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            } else if self.settings_search_input.focus_handle(cx).is_focused(window) {
                let focus = self.settings_focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            } else {
                self.close_settings_discard_preview(window, cx);
            }
        } else if self.search_help_open {
            self.search_help_open = false;
            cx.notify();
        } else if self.expanded_preview {
            self.expanded_preview = false;
            cx.notify();
        } else if let RightPaneMode::InlineImageEdit(st) = &self.right_mode
            && st.text_input_focused(window, cx)
        {
            window.focus(&self.image_focus, cx);
            cx.notify();
        } else if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.cancel_form(window, cx);
        } else if !self.app.query.trim().is_empty() {
            // The next search often adds to the same selection.
            self.set_search_query_text(String::new(), window, cx);
        } else if !self.selection().is_empty() {
            self.clear_selection(cx);
        } else {
            self.close_popup(window, cx);
        }
    }

    fn undo_last_delete(&mut self, _: &UndoDelete, _window: &mut Window, cx: &mut Context<Self>) {
        match self.undo.clone() {
            Some(Undo::Trash(ids)) => self.restore_trashed(ids, cx),
            Some(Undo::Folder(id)) => self.restore_folder(id, cx),
            None => {}
        }
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_escape(window, cx);
    }

    fn quit_on_input_escape(
        &mut self,
        _: &InputEscape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_escape(window, cx);
    }

    fn blob_path_for(&self, hash: &str) -> PathBuf {
        kopipe_store::BlobStore::blob_path_in(&self.blobs_dir, hash)
    }

    fn image_preview_path(&self, item: &HistoryItem) -> Option<PathBuf> {
        if item.kind != ContentKind::Image {
            return None;
        }
        let path = self.blob_path_for(item.blob_hash.as_deref()?);
        path.is_file().then_some(path)
    }

    fn snippet_image_path(&self, snippet: &Snippet) -> Option<PathBuf> {
        let path = self.blob_path_for(snippet.image_blob_hash.as_deref()?);
        path.is_file().then_some(path)
    }

    fn render_right_pane(
        &self,
        now: i64,
        selected_history_item: Option<&HistoryItem>,
        timeline_entry: Option<(usize, &TimelineEntry)>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                let text = editor.read(cx).text();
                let line_count = text.lines_len();
                let char_count = text.len_chars();
                let tool = |icon, label: &'static str, id| {
                    let caption = if compact_preview { "" } else { label };
                    action_button_with_icon(icon, caption, false, palette, id)
                        .when(compact_preview, |el| el.px_1p5().tooltip(make_tooltip(label)))
                };
                let save_action = |icon, label, key: &'static str, primary, id| {
                    let tone = if primary {
                        chrome::ButtonTone::Primary
                    } else {
                        chrome::ButtonTone::Secondary
                    };
                    if compact_preview {
                        chrome::button(id, "", label, None, tone, palette).px_1p5()
                    } else {
                        chrome::button(id, icon, label, Some(key), tone, palette)
                    }
                };
                let ed_trim = editor.clone();
                let ed_single = editor.clone();
                let ed_json = editor.clone();
                let ed_code = editor.clone();
                let ed_quote = editor.clone();
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.accent))
                                            .child(icons::icon_glyph(
                                                icons::PENCIL,
                                                rgb(palette.accent),
                                            ))
                                            .child(self.l10n().inline_edit_title()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .truncate()
                                            .child(t.text_size(line_count, char_count)),
                                    ),
                            )
                            .child(self.insert_button(compact_preview, cx)),
                    )
                    // One-click text transform toolbar + opt-in external editor
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(
                                        tool(icons::CUT, t.pick("Trim", "前後の空白を削除", "去除首尾空白", "앞뒤 공백 제거"), "edit-tf-trim")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let v = ed_trim.read(cx).value().trim().to_string();
                                                ed_trim.update(cx, |s, cx| s.set_value(v, window, cx));
                                                this.show_toast(t.pick("Trimmed whitespace", "前後の空白を削除しました", "已去除首尾空白", "앞뒤 공백을 제거했습니다"), cx);
                                            })),
                                    )
                                    .child(
                                        tool(icons::SINGLE_LINE, t.pick("Join lines", "1行に結合", "合并为单行", "한 줄로 합치기"), "edit-tf-single")
                                        .when(!compact_preview, |el| el.tooltip(make_tooltip(t.tip_join_single_line())))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let v = ed_single
                                                    .read(cx)
                                                    .value()
                                                    .split_whitespace()
                                                    .collect::<Vec<_>>()
                                                    .join(" ");
                                                ed_single.update(cx, |s, cx| s.set_value(v, window, cx));
                                                this.show_toast(t.pick("Joined into single line", "1行に結合しました", "已合并为单行", "한 줄로 합쳤습니다"), cx);
                                            })),
                                    )
                                    .child(
                                        tool(icons::CODE_JSON, t.pick("Format JSON", "JSON を整形", "格式化 JSON", "JSON 정렬"), "edit-tf-json")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_json.read(cx).value().to_string();
                                                match kopipe_core::format_json_pretty(&raw) {
                                                    Ok(pretty) => {
                                                        ed_json.update(cx, |s, cx| s.set_value(pretty, window, cx));
                                                        this.show_toast(t.pick("Formatted JSON", "JSON を整形しました", "已格式化 JSON", "JSON을 정렬했습니다"), cx);
                                                    }
                                                    Err(_) => this.show_toast(t.pick("Not valid JSON", "JSON として読み取れません", "不是有效的 JSON", "올바른 JSON이 아닙니다"), cx),
                                                }
                                            })),
                                    )
                                    .child(
                                        tool(icons::CODE_TAGS, t.pick("Code Block", "コードブロック", "代码块", "코드 블록"), "edit-tf-code")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_code.read(cx).value().to_string();
                                                let wrapped = format!("```\n{}\n```", raw.trim_end());
                                                ed_code.update(cx, |s, cx| s.set_value(wrapped, window, cx));
                                                this.show_toast(t.pick("Wrapped in code block", "コードブロックで囲みました", "已包裹为代码块", "코드 블록으로 감쌌습니다"), cx);
                                            })),
                                    )
                                    .child(
                                        tool(icons::QUOTE, t.pick("Quote", "引用", "引用", "인용"), "edit-tf-quote")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_quote.read(cx).value().to_string();
                                                let quoted = raw
                                                    .lines()
                                                    .map(|l| format!("> {l}"))
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                ed_quote.update(cx, |s, cx| s.set_value(quoted, window, cx));
                                                this.show_toast(t.pick("Quoted lines", "引用形式にしました", "已添加引用前缀", "인용 형식으로 변환했습니다"), cx);
                                            })),
                                    ),
                            )
                            .child(self.external_editor_button(compact_preview, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .id("edit-body").test_support()
                            .key_context("KopipeEditor").child(Textarea::new(editor).h_full()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                tool(icons::SAVE, t.save_file(), "edit-save-file")
                                .when(!compact_preview, |el| el.tooltip(make_tooltip("Ctrl+Shift+S")))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_current_to_file(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        save_action(icons::CLOSE, self.l10n().cancel_btn(), "Esc", false, "edit-cancel")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.cancel_form(window, cx);
                                            })),
                                    )
                                    .child(
                                        save_action(icons::SAVE, t.save_only(), "Ctrl+Alt+S", true, "edit-save-only")
                                            .tooltip(make_tooltip("Ctrl+Alt+S"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_inline_text_edit(false, window, cx);
                                            }))
                                            .test_support(),
                                    )
                                    .child(
                                        save_action(
                                            icons::SAVE,
                                            self.save_edit_label(),
                                            "Ctrl+S",
                                            false,
                                            "edit-save-paste",
                                        )
                                        .tooltip(make_tooltip("Ctrl+S"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_inline_text_edit(true, window, cx);
                                        }))
                                        .test_support(),
                                    )
                                    .child(
                                        save_action(
                                            icons::PASTE,
                                            self.paste_once_label(),
                                            "Ctrl+Enter",
                                            false,
                                            "edit-paste",
                                        )
                                        .tooltip(make_tooltip("Ctrl+Enter"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_edit_paste(&ConfirmEditPaste, window, cx);
                                            })).test_support(),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::InlineImageEdit(state) => {
                let max_size = state.max_display_size();
                let picture_size = size(DevicePixels::from(state.width), state.height.into());
                let bounds_cell = state.canvas_bounds.clone();
                let preview_path = state.preview_path.clone();
                let active_tool = state.tool;
                let active_color = state.color_rgb;
                let undo_count = state.ops.len();
                let redo_count = state.redo_ops.len();
                let active_fmt = state.export_format;
                let jpeg_quality = state.jpeg_quality;
                let resize_pct = state.resize_percent;
                let est_label = format_bytes(state.exported_size());
                let dims_label = format!("{}x{} · {}% · ~{}", state.width, state.height, resize_pct, est_label);
                let drag_rect = state.current_drag_rect();
                let drag_line = (active_tool == ImageEditTool::Arrow)
                    .then(|| state.current_drag_line())
                    .flatten();
                let typed_label = state
                    .text_input
                    .as_ref()
                    .map(|input| input.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                let uses_color = matches!(
                    active_tool,
                    ImageEditTool::Highlight | ImageEditTool::Arrow | ImageEditTool::Text
                );
                let preview_path_str_save = preview_path.to_string_lossy().to_string();
                let accent_u32 = palette.accent;
                let sep = || div().w(px(1.0)).h(px(16.0)).mx_0p5().bg(hex_alpha(palette.border, 0.7));

                div()
                    .key_context("KopipeImageEdit")
                    .track_focus(&self.image_focus)
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap_1p5()
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .justify_between()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(ImageEditTool::ALL.iter().copied().enumerate().map(
                                                |(ti, tool)| {
                                                    let is_active = tool == active_tool;
                                                    let key_num = ["1", "2", "3", "4", "5"][ti];
                                                    let tone = if is_active {
                                                        chrome::ButtonTone::Primary
                                                    } else {
                                                        chrome::ButtonTone::Secondary
                                                    };
                                                    chrome::button(
                                                        match ti {
                                                            0 => "img-tool-0",
                                                            1 => "img-tool-1",
                                                            2 => "img-tool-2",
                                                            3 => "img-tool-3",
                                                            _ => "img-tool-4",
                                                        },
                                                        icons::image_tool_icon(tool),
                                                        tool.label(t),
                                                        Some(key_num),
                                                        tone,
                                                        palette,
                                                    )
                                                    .px_2()
                                                    .py_1()
                                                    .tooltip(make_tooltip(tool.label(t)))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let placeholder = this.l10n().pick(
                                                            "Type label, then click image to place",
                                                            "注釈を入力して画像をクリック",
                                                            "输入标注后点击图片放置",
                                                            "주석을 입력하고 이미지를 클릭하세요",
                                                        );
                                                        if let RightPaneMode::InlineImageEdit(st) =
                                                            &mut this.right_mode
                                                        {
                                                            st.tool = tool;
                                                            if tool == ImageEditTool::Text {
                                                                let input = st.ensure_text_input(window, cx, placeholder);
                                                                window.focus(&input.focus_handle(cx), cx);
                                                            } else {
                                                                window.focus(&this.image_focus, cx);
                                                            }
                                                            cx.notify();
                                                        }
                                                    }))
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_1()
                                            .when(drag_out::is_supported(cx), |el| {
                                                let handle = action_button_with_icon(
                                                    icons::GRIP,
                                                    t.pick("Drag to an app", "ドラッグで渡す", "拖到应用", "앱으로 끌기"),
                                                    false,
                                                    palette,
                                                    "img-drag-out",
                                                );
                                                let picture = preview_path.clone();
                                                let handle = self.drag_picture(handle, PictureDrag::Edited, picture, cx);
                                                el.child(handle.cursor_grab().test_support())
                                            })
                                            .child(
                                                action_button_with_icon(
                                                    icons::UNDO,
                                                    &format!(
                                                        "{} ({undo_count})",
                                                        t.pick("Undo", "元に戻す", "撤销", "실행 취소")
                                                    ),
                                                    false,
                                                    palette,
                                                    "img-undo",
                                                )
                                                .when(undo_count == 0, |el| el.opacity(0.45))
                                                .tooltip(make_tooltip("Ctrl+Z"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let err = if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.undo();
                                                        st.take_error()
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(msg) = err {
                                                        this.show_toast(msg, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                action_button_with_icon(
                                                    icons::REDO,
                                                    "",
                                                    false,
                                                    palette,
                                                    "img-redo",
                                                )
                                                .px_2()
                                                .when(redo_count == 0, |el| el.opacity(0.45))
                                                .tooltip(make_tooltip(t.pick(
                                                    "Redo (Ctrl+Shift+Z)",
                                                    "やり直す (Ctrl+Shift+Z)",
                                                    "重做 (Ctrl+Shift+Z)",
                                                    "다시 실행 (Ctrl+Shift+Z)",
                                                )))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let err = if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.redo();
                                                        st.take_error()
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(msg) = err {
                                                        this.show_toast(msg, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                action_button_with_icon(
                                                    icons::RESTORE,
                                                    t.pick("Reset", "リセット", "重置", "초기화"),
                                                    false,
                                                    palette,
                                                    "img-reset",
                                                )
                                                .when(undo_count == 0, |el| el.opacity(0.45))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let err = if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.reset();
                                                        st.take_error()
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(msg) = err {
                                                        this.show_toast(msg, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        action_button("-10%", false, palette, "img-resize-minus")
                                            .px_2()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let err = if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    let next = st.resize_percent.saturating_sub(10).max(10);
                                                    st.set_resize_percent(next);
                                                    st.take_error()
                                                } else {
                                                    None
                                                };
                                                if let Some(msg) = err {
                                                    this.show_toast(msg, cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .children([25u8, 50, 75, 100].into_iter().map(|pct| {
                                        let is_cur = resize_pct == pct;
                                        action_button(
                                            match pct {
                                                25 => "25%",
                                                50 => "50%",
                                                75 => "75%",
                                                _ => "100%",
                                            },
                                            is_cur,
                                            palette,
                                            match pct {
                                                25 => "img-resize-25",
                                                50 => "img-resize-50",
                                                75 => "img-resize-75",
                                                _ => "img-resize-100",
                                            },
                                        )
                                        .px_2()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let err = if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                            {
                                                st.set_resize_percent(pct);
                                                st.take_error()
                                            } else {
                                                None
                                            };
                                            if let Some(msg) = err {
                                                this.show_toast(msg, cx);
                                            }
                                            cx.notify();
                                        }))
                                    }))
                                    .child(
                                        action_button("+10%", false, palette, "img-resize-plus")
                                            .px_2()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let err = if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    let next = (st.resize_percent + 10).min(100);
                                                    st.set_resize_percent(next);
                                                    st.take_error()
                                                } else {
                                                    None
                                                };
                                                if let Some(msg) = err {
                                                    this.show_toast(msg, cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(sep())
                                    .children(
                                        [
                                            ImageExportFormat::Png,
                                            ImageExportFormat::Jpeg,
                                            ImageExportFormat::Webp,
                                        ]
                                        .into_iter()
                                        .map(|fmt| {
                                            action_button(
                                                fmt.label(),
                                                active_fmt == fmt,
                                                palette,
                                                match fmt {
                                                    ImageExportFormat::Png => "img-fmt-png",
                                                    ImageExportFormat::Jpeg => "img-fmt-jpg",
                                                    ImageExportFormat::Webp => "img-fmt-webp",
                                                },
                                            )
                                            .px_2()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.set_export_format(fmt);
                                                    cx.notify();
                                                }
                                            }))
                                        }),
                                    )
                                    .when(active_fmt == ImageExportFormat::Jpeg, |el| {
                                        el.children([60u8, 75, 85, 95].into_iter().map(|q| {
                                            action_button(
                                                match q {
                                                    60 => "Q60",
                                                    75 => "Q75",
                                                    85 => "Q85",
                                                    _ => "Q95",
                                                },
                                                jpeg_quality == q,
                                                palette,
                                                match q {
                                                    60 => "img-q-60",
                                                    75 => "img-q-75",
                                                    85 => "img-q-85",
                                                    _ => "img-q-95",
                                                },
                                            )
                                            .px_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.set_jpeg_quality(q);
                                                    cx.notify();
                                                }
                                            }))
                                        }))
                                    })
                                    .child(
                                        chrome::button(
                                            "img-export-fmt",
                                            icons::SAVE,
                                            &format!("{} {}", t.pick("Export", "書き出し", "导出", "내보내기"), active_fmt.label()),
                                            Some("Ctrl+Shift+S"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| this.save_current_to_file(cx))),
                                    )
                                    .when(uses_color, |el| {
                                        el.child(sep()).child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1()
                                                .children(image_editor::ANNOTATION_COLORS.iter().copied().enumerate().map(|(ci, (name, hex))| {
                                                    let selected = active_color == hex;
                                                    let border = if selected { rgb(palette.accent) } else { hex_alpha(palette.border, 0.9) };
                                                    div()
                                                        .id(("img-color", ci))
                                                        .test_support()
                                                        .p(px(2.0))
                                                        .rounded_full()
                                                        .border_2()
                                                        .border_color(border)
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(name))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                                                                st.color_rgb = hex;
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(div().size(px(14.0)).rounded_full().bg(rgb(hex)))
                                                })),
                                        )
                                    }),
                            )
                            .when_some(
                                (active_tool == ImageEditTool::Text)
                                    .then(|| {
                                        if let RightPaneMode::InlineImageEdit(st) = &self.right_mode {
                                            st.text_input.clone()
                                        } else {
                                            None
                                        }
                                    })
                                    .flatten(),
                                |el, text_input| {
                                    el.child(
                                        div()
                                            .key_context("KopipeImageText")
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&text_input).id("img-text-input").small()),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_color(rgb(palette.muted))
                                                    .child(chrome::kbd_chip("Enter", false, palette))
                                                    .child(t.pick(
                                                        "then click image",
                                                        "のあと画像をクリック",
                                                        "后点击图片",
                                                        "후 이미지 클릭",
                                                    )),
                                            ),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .id("img-edit-area")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(self.inner_alpha())
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("img-edit-surface")
                                    .relative()
                                    .size_full()
                                    .max_w(max_size.width)
                                    .max_h(max_size.height)
                                    .cursor_crosshair()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                            let placeholder = this.l10n().pick(
                                                "Type label, then click image to place",
                                                "注釈を入力して画像をクリック",
                                                "输入标注后点击图片放置",
                                                "주석을 입력하고 이미지를 클릭하세요",
                                            );
                                            let empty_hint = this.l10n().pick(
                                                "Type text first, then click the image",
                                                "先にテキストを入力してから画像をクリックしてください",
                                                "请先输入文字，再点击图片",
                                                "먼저 텍스트를 입력한 뒤 이미지를 클릭하세요",
                                            );
                                            let mut need_toast = None;
                                            if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                                && let Some(pt) = st.normalized_point(ev.position)
                                            {
                                                if st.tool == ImageEditTool::Text {
                                                    let input = st.ensure_text_input(window, cx, placeholder);
                                                    let label = input.read(cx).value().to_string();
                                                    if label.trim().is_empty() {
                                                        window.focus(&input.focus_handle(cx), cx);
                                                        need_toast = Some(empty_hint.to_string());
                                                    } else {
                                                        st.add_text(pt.0, pt.1, label);
                                                        need_toast = st.take_error();
                                                        input.update(cx, |state, cx| state.set_value("", window, cx));
                                                        window.focus(&this.image_focus, cx);
                                                    }
                                                } else {
                                                    st.drag_start = Some(pt);
                                                    st.drag_current = Some(pt);
                                                }
                                            }
                                            if let Some(msg) = need_toast {
                                                this.show_toast(msg, cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                                        if let RightPaneMode::InlineImageEdit(st) =
                                            &mut this.right_mode
                                            && st.drag_start.is_some()
                                            && let Some(pt) = st.normalized_point(ev.position)
                                        {
                                            st.drag_current = Some(pt);
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseUpEvent, _, cx| {
                                            let err = if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                                && st.drag_start.is_some()
                                            {
                                                if let Some(pt) = st.normalized_point(ev.position) {
                                                    st.drag_current = Some(pt);
                                                }
                                                st.commit_drag();
                                                st.take_error()
                                            } else {
                                                None
                                            };
                                            if let Some(msg) = err {
                                                this.show_toast(msg, cx);
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    // In the normal flow the picture's own proportions would push it out of the surface.
                                    .child(
                                        img(preview_path)
                                            .id("img-edit-picture")
                                            .absolute()
                                            .inset_0()
                                            .size_full()
                                            .object_fit(ObjectFit::Contain)
                                            .test_support(),
                                    )
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                let picture = ObjectFit::Contain.get_bounds(bounds, picture_size);
                                                bounds_cell.set(picture);
                                                picture
                                            },
                                            move |_, picture, window, _| {
                                                let at = |x, y| picture.origin + point(picture.size.width * x, picture.size.height * y);
                                                if let Some(((x0, y0), (x1, y1))) = drag_line {
                                                    let p0 = at(x0, y0);
                                                    let p1 = at(x1, y1);
                                                    let dx = f32::from(p1.x - p0.x);
                                                    let dy = f32::from(p1.y - p0.y);
                                                    let len = dx.hypot(dy);
                                                    if len > 2.0 {
                                                        let mut path = PathBuilder::stroke(px(3.0));
                                                        path.move_to(p0);
                                                        path.line_to(p1);
                                                        let head = (len * 0.22).clamp(10.0, 22.0);
                                                        let angle = dy.atan2(dx);
                                                        let spread = 0.48f32;
                                                        for sign in [-1.0f32, 1.0] {
                                                            let a = angle + std::f32::consts::PI + sign * spread;
                                                            path.move_to(p1);
                                                            path.line_to(point(
                                                                p1.x + px(head * a.cos()),
                                                                p1.y + px(head * a.sin()),
                                                            ));
                                                        }
                                                        if let Ok(built) = path.build() {
                                                            window.paint_path(built, rgb(active_color));
                                                        }
                                                    }
                                                    return;
                                                }
                                                let Some(r) = drag_rect else { return };
                                                let bounds = Bounds::from_corners(at(r.x, r.y), at(r.x + r.w, r.y + r.h));
                                                let frame_color = if active_tool == ImageEditTool::Highlight {
                                                    rgb(active_color)
                                                } else {
                                                    rgb(accent_u32)
                                                };
                                                let frame = outline(bounds, frame_color, BorderStyle::Solid);
                                                window.paint_quad(frame.border_widths(px(2.)));
                                            },
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .id("img-edit-status")
                                    .test_support()
                                    .flex_1()
                                    .min_w(px(140.0))
                                    .truncate()
                                    .text_color(rgb(palette.muted))
                                    .child(if active_tool == ImageEditTool::Text {
                                        if typed_label.is_empty() {
                                            format!(
                                                "{} · {dims_label}",
                                                t.pick(
                                                    "Type text, then click image",
                                                    "テキストを入力して画像をクリック",
                                                    "输入文字后点击图片",
                                                    "텍스트를 입력하고 이미지를 클릭하세요",
                                                )
                                            )
                                        } else {
                                            let preview_txt: String = typed_label.chars().take(20).collect();
                                            format!(
                                                "{} \"{preview_txt}\" · {dims_label}",
                                                t.pick(
                                                    "Click image to place",
                                                    "画像をクリックして配置:",
                                                    "点击图片放置",
                                                    "이미지를 클릭해 배치:",
                                                )
                                            )
                                        }
                                    } else {
                                        match t.0 {
                                            UiLanguage::En => format!(
                                                "Drag to apply {} · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                            UiLanguage::Ja => format!(
                                                "ドラッグで{}を適用 · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                            UiLanguage::Zh => format!(
                                                "拖动以应用{} · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                            UiLanguage::Ko => format!(
                                                "드래그하여 {} 적용 · {dims_label}",
                                                active_tool.label(t)
                                            ),
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_shrink_0()
                                    .gap_2()
                                    .child(
                                        chrome::button(
                                            "img-cancel",
                                            icons::CLOSE,
                                            t.cancel_btn(),
                                            Some("Esc"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_form(window, cx);
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "img-save-paste",
                                            icons::SAVE,
                                            self.save_edit_label(),
                                            Some("Ctrl+S"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_image_file(
                                                preview_path_str_save.clone(),
                                                PasteStrategy::Auto,
                                                this.app.target_window.clone(),
                                                true,
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "img-paste",
                                            icons::PASTE,
                                            self.paste_once_label(),
                                            Some("Ctrl+Enter"),
                                            chrome::ButtonTone::Primary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_edit_paste(&ConfirmEditPaste, window, cx);
                                        }))
                                        .test_support(),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::SnippetVariableForm { fields, fields_scroll, .. } => {
                let Some(Draft { kind: DraftKind::Fields { snippet, placeholders, strategy }, .. }) = &self.app.draft
                else {
                    return div().into_any_element();
                };
                let (icon, submit_label) = if *strategy == PasteStrategy::CopyOnly {
                    (icons::COPY, t.copy_btn())
                } else {
                    (icons::PASTE, t.pick("Paste", "ペースト", "粘贴", "붙여넣기"))
                };
                let has_choices = fields.iter().any(|field| matches!(field, PlaceholderField::Choice { .. }));
                let hint = if has_choices {
                    t.pick(
                        "Tab / Shift+Tab to move · Arrows to choose",
                        "Tab / Shift+Tab で移動 · 矢印キーで選択",
                        "Tab / Shift+Tab 切换字段 · 方向键选择选项",
                        "Tab / Shift+Tab 입력란 이동 · 방향키로 선택",
                    )
                } else {
                    t.pick(
                        "Tab / Shift+Tab to move", "Tab / Shift+Tab で移動",
                        "Tab / Shift+Tab 切换字段", "Tab / Shift+Tab 입력란 이동",
                    )
                };
                let values = self.collect_snippet_form_values(cx);
                let live_preview =
                    expand_template(&snippet.body, &values, &self.app.builtin_context());
                div()
                    .key_context("KopipeFormInput")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2p5()
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(icons::SNIPPET, rgb(palette.accent)))
                                    .child(div().truncate().child(snippet.title.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(hint),
                            ),
                    )
                    .child(
                        div()
                            .id("snippet-fields")
                            .v_flex()
                            .gap_2()
                            .max_h(relative(0.6))
                            .overflow_y_scroll()
                            .track_scroll(fields_scroll)
                            .test_support()
                            .children(placeholders.iter().zip(fields.iter()).enumerate().map(
                                |(idx, (ph, field))| match field {
                                    PlaceholderField::Text(ent) => div()
                                        .flex_shrink_0()
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ph.name.clone()),
                                        )
                                        .child(Input::new(ent))
                                        .into_any_element(),
                                    PlaceholderField::Choice { options, selected, focus } => div()
                                        .id(("snippet-choice", idx))
                                        .flex_shrink_0()
                                        .test_support()
                                        .track_focus(focus)
                                        .key_context("KopipeChoice")
                                        .on_action(cx.listener(move |this, _: &SelectPrev, _, cx| {
                                            this.step_snippet_choice(idx, -1, cx);
                                        }))
                                        .on_action(cx.listener(move |this, _: &SelectNext, _, cx| {
                                            this.step_snippet_choice(idx, 1, cx);
                                        }))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(rgba(0))
                                        .focus(|style| style.border_color(rgb(palette.accent)))
                                        .p_1()
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ph.name.clone()),
                                        )
                                        .child(
                                            div().h_flex().flex_wrap().gap_1p5().children(
                                                options.iter().enumerate().map(|(opt_i, opt)| {
                                                    let is_sel = opt_i == *selected;
                                                    let (bg, fg, border_c) = if is_sel {
                                                        (
                                                            rgb(palette.accent),
                                                            rgb(palette.background),
                                                            rgb(palette.accent),
                                                        )
                                                    } else {
                                                        (
                                                            self.inner_alpha(),
                                                            rgb(palette.foreground),
                                                            hex_alpha(palette.border, 0.7),
                                                        )
                                                    };
                                                    div()
                                                        .id(("choice-opt", idx * 100 + opt_i))
                                                        .px_2p5()
                                                        .py_1()
                                                        .rounded_md()
                                                        .text_xs()
                                                        .font_weight(if is_sel { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                                        .border_1()
                                                        .border_color(border_c)
                                                        .bg(bg)
                                                        .text_color(fg)
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            if is_sel {
                                                                s.opacity(0.92)
                                                            } else {
                                                                s.bg(rgb(palette.selection_bg))
                                                                    .border_color(rgb(palette.accent))
                                                            }
                                                        })
                                                        .active(|s| s.opacity(0.78))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                if let RightPaneMode::SnippetVariableForm {
                                                                    fields,
                                                                    ..
                                                                } = &mut this.right_mode
                                                                    && let Some(
                                                                        PlaceholderField::Choice {
                                                                            selected,
                                                                            focus,
                                                                            ..
                                                                        },
                                                                    ) = fields.get_mut(idx)
                                                                {
                                                                    *selected = opt_i;
                                                                    window.focus(focus, cx);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(opt.clone())
                                                }),
                                            ),
                                        )
                                        .into_any_element(),
                                },
                            )),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick("Preview", "プレビュー", "预览", "미리보기")),
                            )
                            .child(
                                div()
                                    .id("snippet-var-preview")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(hex_alpha(palette.border, 0.5))
                                    .text_sm()
                                    .child(live_preview),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .justify_end()
                            .gap_2()
                            .text_xs()
                            .child(
                                chrome::button(
                                    "var-back",
                                    icons::CLOSE,
                                    t.cancel_btn(),
                                    Some("Esc"),
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_form(window, cx);
                                    })),
                            )
                            .child(
                                chrome::button(
                                    "var-submit",
                                    icon,
                                    submit_label,
                                    Some("Enter"),
                                    chrome::ButtonTone::Primary,
                                    palette,
                                )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_snippet_form(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::NewHistoryForm { body_input, .. } => {
                let text = body_input.read(cx).text();
                let line_count = text.lines_len();
                let char_count = text.len_chars();
                div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(icons::PLUS, rgb(palette.accent)))
                                        .child(t.new_text_label(self.app.category)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .truncate()
                                        .child(t.text_size(line_count, char_count)),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .text_xs()
                                .child(
                                    action_button_with_icon(
                                        icons::SNIPPET,
                                        t.pick("As Snippet", "スニペットへ", "转到片段", "스니펫으로"),
                                        false,
                                        palette,
                                        "switch-new-snip",
                                    )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_new_snippet_form(window, cx);
                                        })).test_support(),
                                )
                                .child(
                                    action_button_with_icon(
                                        icons::LOCK,
                                        t.pick("As Secret", "シークレットへ", "转到密钥", "비밀로"),
                                        false,
                                        palette,
                                        "switch-new-sec",
                                    )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_new_secret_form(window, cx);
                                        })).test_support(),
                                ),
                        ),
                )
                .child(div().flex_1().min_h_0().key_context("KopipeEditor").child(Textarea::new(body_input).h_full()))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .text_xs()
                        .flex_wrap()
                        .child(self.insert_button(compact_preview, cx))
                        .child(self.external_editor_button(compact_preview, cx))
                        .child(div().flex_1())
                        .child(
                            chrome::button(
                                "new-hist-cancel",
                                icons::CLOSE,
                                t.cancel_btn(),
                                (!compact_preview).then_some("Esc"),
                                chrome::ButtonTone::Secondary,
                                palette,
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                })).test_support(),
                        )
                        .child(
                            chrome::button(
                                "new-hist-save",
                                icons::SAVE,
                                t.pick("Save", "保存", "保存", "저장"),
                                (!compact_preview).then_some("Ctrl+Enter"),
                                chrome::ButtonTone::Primary,
                                palette,
                            )
                            .tooltip(make_tooltip("Ctrl+Enter / Ctrl+S"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_new_history_form(window, cx);
                            }))
                            .test_support(),
                        ),
                )
                .into_any_element()
            }
            RightPaneMode::NewSecretForm {
                label_input,
                value_input,
            } => div()
                .key_context("KopipeFormInput")
                .v_flex()
                .flex_1()
                .min_h_0()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.accent))
                        .child(icons::icon_glyph(icons::LOCK, rgb(palette.accent)))
                        .child(t.cmd_new_secret()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted))
                        .child(t.pick(
                            "Values are hidden here and encrypted on this device.",
                            "値は伏せ字で表示し、この端末に暗号化して保存します。",
                            "密钥值会隐藏显示，并加密保存在此设备上。",
                            "값은 화면에서 가려지며 이 기기에 암호화되어 저장됩니다.",
                        )),
                )
                .child(Input::new(label_input))
                .child(Input::new(value_input).mask_toggle())
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .text_xs()
                        .child(
                            chrome::button(
                                "new-sec-cancel",
                                icons::CLOSE,
                                t.cancel_btn(),
                                Some("Esc"),
                                chrome::ButtonTone::Secondary,
                                palette,
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                })),
                        )
                        .child(
                            chrome::button(
                                "new-sec-save",
                                icons::SAVE,
                                t.pick("Save", "保存", "保存", "저장"),
                                Some("Ctrl+Enter"),
                                chrome::ButtonTone::Primary,
                                palette,
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_new_secret_form(window, cx);
                                })),
                        ),
                )
                .into_any_element(),
            RightPaneMode::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
                image_blob_hash,
            } => {
                let preview_img = image_blob_hash
                    .as_deref()
                    .map(|h| self.blob_path_for(h))
                    .filter(|p| p.is_file());
                div()
                .key_context("KopipeSnippetForm")
                .v_flex()
                .flex_1()
                .min_h_0()
                .gap_2()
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.accent))
                                .child(icons::icon_glyph(
                                    if preview_img.is_some() { icons::IMAGE } else { icons::SNIPPET },
                                    rgb(palette.accent),
                                ))
                                .child(if preview_img.is_some() {
                                    t.pick("New image snippet", "新しい画像スニペット", "新建图片片段", "새 이미지 스니펫")
                                } else {
                                    t.pick("New snippet", "新しいスニペット", "新建片段", "새 스니펫")
                                }),
                        )
                        .child(self.insert_button(compact_preview, cx)),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(div().w(px(140.0)).child(Input::new(folder_input)))
                        .child(div().flex_1().child(Input::new(title_input))),
                )
                .children(self.folder_suggestions(folder_input, cx))
                .when_some(preview_img, |el, path| {
                    el.child(
                        div()
                            .h(px(120.0))
                            .w_full()
                            .rounded_md()
                            .bg(rgb(palette.background))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(img(path).max_w_full().max_h_full().object_fit(ObjectFit::Contain)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .key_context("KopipeEditor").child(Textarea::new(body_input).h_full()),
                )
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .text_xs()
                        .child(
                            chrome::button(
                                "new-snip-cancel",
                                icons::CLOSE,
                                t.cancel_btn(),
                                Some("Esc"),
                                chrome::ButtonTone::Secondary,
                                palette,
                            ).test_support().on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                }),
                            ),
                        )
                        .child(
                            chrome::button(
                                "new-snip-save",
                                icons::SAVE,
                                t.pick("Save", "保存", "保存", "저장"),
                                Some("Ctrl+Enter"),
                                chrome::ButtonTone::Primary,
                                palette,
                            ).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.save_new_snippet_form(window, cx);
                                }),
                            ),
                        ),
                )
                .into_any_element()
            }
            RightPaneMode::Preview => {
                if self.app.category == CategoryTab::Snippets {
                    let visible = self.app.visible_snippets();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(snip) = visible.get(idx).copied() else {
                        return render_empty_state(
                            icons::SNIPPET,
                            self.l10n().empty_snippets(),
                            false,
                            palette,
                        );
                    };
                    let snip_img = self.snippet_image_path(snip);
                    if let Some(img_path) = snip_img {
                        let drag = PictureDrag::Row(Box::new(Picked::Snippet(snip.clone())));
                        return div()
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
                                            .child(icons::icon_glyph(icons::IMAGE, rgb(palette.accent)))
                                            .child(snip.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .children(self.folder_tag(snip))
                                            .child(self.l10n().use_count(snip.use_count)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("snip-img-preview")
                                    .flex_1()
                                    .min_h_0()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|el| self.zoom_picture(el, drag, img_path.clone(), cx))
                                    .child(
                                        img(img_path)
                                            .max_w_full()
                                            .max_h_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                    .test_support(),
                            )
                            .when(!snip.body.trim().is_empty(), |el| {
                                el.child(
                                    div()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(snip.body.clone()),
                                )
                            })
                            .into_any_element();
                    }
                    let vars = extract_custom_placeholders(&snip.body);
                    let preview =
                        expand_template(&snip.body, &BTreeMap::new(), &self.app.builtin_context());
                    return div()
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
                                        .child(icons::icon_glyph(
                                            icons::SNIPPET,
                                            rgb(palette.accent),
                                        ))
                                        .child(snip.title.clone()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .children(self.folder_tag(snip))
                                        .child(self.l10n().use_count(snip.use_count)),
                                ),
                        )
                        .when(!vars.is_empty(), |el| {
                            el.child(div().h_flex().gap_1p5().text_xs().children(vars.iter().map(
                                |v| {
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(palette.background))
                                        .text_color(rgb(palette.accent))
                                        .child(format!("{{{{{}}}}}", v.name))
                                },
                            )))
                        })
                        .child(
                            div()
                                .id(("snip-body-scroll", idx))
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_2p5()
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .text_sm()
                                .child(highlight::match_text(
                                    snip.body.clone(),
                                    &self.app.query,
                                    palette,
                                    self.app.config.features.romaji_search,
                                    false,
                                )),
                        )
                        .when(preview != snip.body || !vars.is_empty(), |el| {
                            el.child(
                                div()
                                    .v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(t.pick("Expanded preview", "展開結果", "展开结果", "치환 미리보기")),
                                    )
                                    .child(
                                        div()
                                            .id(("snip-expanded-scroll", idx))
                                            .max_h(px(120.0))
                                            .overflow_y_scroll()
                                            .p_2()
                                            .rounded_md()
                                            .bg(self.inner_alpha())
                                            .text_xs()
                                            .text_color(rgb(palette.foreground))
                                            .child(preview),
                                    ),
                            )
                        })
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.copy_btn()
                            } else {
                                t.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                            };
                            div()
                                .h_flex()
                                .flex_wrap()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1p5()
                                        .child(
                                            chrome::button(
                                                "snip-move-btn",
                                                icons::FOLDER,
                                                folders::FolderPrompt::Move.title(t),
                                                Some("Ctrl+M"),
                                                chrome::ButtonTone::Secondary,
                                                palette,
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.move_to_folder(&MoveToFolder, window, cx);
                                            })),
                                        )
                                        .child(
                                            chrome::button(
                                                "snip-delete-btn",
                                                icons::TRASH,
                                                t.pick("Delete", "削除", "删除", "삭제"),
                                                Some("Ctrl+D"),
                                                chrome::ButtonTone::Danger,
                                                palette,
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.delete_selected(&DeleteSelected, window, cx);
                                            })),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1p5()
                                        .when(!copies, |el| {
                                            el.child(
                                                chrome::button(
                                                    "snip-copy-btn",
                                                    icons::COPY,
                                                    t.copy_btn(),
                                                    Some("Shift+Enter"),
                                                    chrome::ButtonTone::Secondary,
                                                    palette,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                                })),
                                            )
                                        })
                                        .child(
                                            chrome::button(
                                                "snip-paste-btn",
                                                primary_icon,
                                                primary_label,
                                                Some("Enter"),
                                                chrome::ButtonTone::Primary,
                                                palette,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                            })),
                                        ),
                                )
                        })
                        .into_any_element();
                }

                if self.app.category == CategoryTab::Files {
                    let visible = self.app.visible_recent_files();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(file) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.app.files_loaded {
                            (icons::SYNC, t.loading_files(), true)
                        } else {
                            (icons::FOLDER, t.empty_files(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let path_display = file.path.to_string_lossy().to_string();
                    let (f_icon, f_icon_color) = icons::file_icon(&file.file_name, file.is_image, palette);
                    return div()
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
                                        .child(icons::icon_glyph(f_icon, f_icon_color))
                                        .child(file.file_name.clone()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(icons::icon_glyph(
                                            icons::FOLDER,
                                            rgb(palette.muted),
                                        ))
                                        .child(format!(
                                            "{} · {}",
                                            file.folder_label,
                                            format_bytes(file.byte_size)
                                        )),
                                ),
                        )
                        .when(file.is_image, |el| {
                            el.child(
                                div()
                                    .id("file-preview")
                                    .map(|el| {
                                        let drag = PictureDrag::Row(Box::new(Picked::File(file.clone())));
                                        self.zoom_picture(el, drag, file.path.clone(), cx)
                                    })
                                    .test_support()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .child(
                                        img(file.path.clone())
                                            .max_w_full()
                                            .max_h_full()
                                            .object_fit(ObjectFit::Contain),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .v_flex()
                                .gap_1()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(rgb(palette.foreground))
                                        .child(path_display),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.muted))
                                        .child(format!(
                                            "{} {}",
                                            self.l10n().pick("Modified", "更新", "修改于", "수정"),
                                            self.l10n().relative_time(now, file.modified_ms)
                                        )),
                                ),
                        )
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.pick("Copy Path", "パスをコピー", "复制路径", "경로 복사")
                            } else {
                                t.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                            };
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .when(!copies, |el| {
                                    el.child(
                                        chrome::button(
                                            "file-copy-path",
                                            icons::COPY,
                                            t.pick("Copy Path", "パスをコピー", "复制路径", "경로 복사"),
                                            Some("Shift+Enter"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    chrome::button(
                                        "file-paste-uri",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    })),
                                )
                        })
                        .into_any_element();
                }

                if self.app.category == CategoryTab::Timeline {
                    let Some((idx, entry)) = timeline_entry else {
                        return render_empty_state(
                            icons::HISTORY,
                            self.l10n().empty_timeline(),
                            false,
                            palette,
                        );
                    };
                    let (badge_icon, badge, badge_color) = match entry.source {
                        TimelineSource::Clipboard => (icons::CLIPBOARD, self.l10n().pick("Copy", "コピー", "复制", "복사"), rgb(palette.accent)),
                        TimelineSource::Shell => (icons::TERMINAL, self.l10n().pick("Command", "コマンド", "命令", "명령"), rgb(palette.success())),
                    };
                    let copies = self.app.default_copies();
                    let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                    let primary_label = if copies {
                        self.l10n().copy_btn()
                    } else {
                        self.l10n().pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                    };
                    return div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_3()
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
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(badge_color)
                                        .child(icons::icon_glyph(badge_icon, badge_color))
                                        .child(format!("{badge} · {}", entry.origin)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(self.l10n().relative_time(now, entry.timestamp_ms)),
                                ),
                        )
                        .children(self.selected_link().map(|link| self.link_card(link, compact_preview, cx)))
                        .child(
                            div()
                                .id(("timeline-preview-scroll", idx))
                                .flex_1()
                                .min_h_0()
                                .p_3()
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .text_sm()
                                .overflow_y_scroll()
                                .child(highlight::styled_text_with_romaji(
                                    entry.text.clone(),
                                    matches!(entry.source, TimelineSource::Shell) || highlight::looks_like_code(&entry.text),
                                    &self.app.query,
                                    palette,
                                    self.app.config.features.romaji_search,
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    chrome::button(
                                        "timeline-copy",
                                        icons::COPY,
                                        self.l10n().copy_btn(),
                                        Some("Shift+Enter"),
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                    }))
                                    .test_support(),
                                )
                                .child(
                                    chrome::button(
                                        "timeline-paste",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    }))
                                    .test_support(),
                                ),
                        )
                        .into_any_element();
                }

                if self.app.category == CategoryTab::Secrets {
                    let visible = self.app.visible_secrets();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(sec) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.app.secrets_loaded {
                            (icons::SYNC, t.loading_secrets(), true)
                        } else {
                            (icons::LOCK, t.empty_secrets(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let sec_id = sec.id;
                    let revealed_val = self
                        .revealed_secret
                        .as_ref()
                        .filter(|(rid, _)| *rid == sec_id)
                        .map(|(_, val)| val.clone());
                    let display_secret = revealed_val
                        .clone()
                        .unwrap_or_else(|| sec.masked_preview.clone());
                    let masked_for_copy = sec.masked_preview.clone();
                    let expiry = t.secret_expiry(sec.pinned, sec.expires_at_ms, now);
                    let origin = match sec.detector.as_str() {
                        "manual" => t.pick("Added by hand", "手動で追加", "手动添加", "직접 추가"),
                        _ => sec.source_app.as_deref().unwrap_or(&sec.detector),
                    };
                    let meta = format!("{origin} · {expiry}");
                    return div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_3()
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
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(icons::KEY, rgb(palette.accent)))
                                        .when(sec.pinned, |el| el.child(pin_icon(rgb(palette.accent))))
                                        .child(sec.label.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(meta),
                                ),
                        )
                        .child(
                            div()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .border_1()
                                .border_color(if revealed_val.is_some() {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.border)
                                })
                                .text_sm()
                                .text_color(rgb(palette.foreground))
                                .child(display_secret),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(t.pick(
                                    "Enter pastes the full value. Shift+Enter copies it to the clipboard. Values are encrypted locally.",
                                    "Enter で値を貼り付け、Shift+Enter でクリップボードにコピーします。値はこの端末に暗号化して保存されます。",
                                    "Enter 粘贴完整密钥值。Shift+Enter 将其复制到剪贴板。密钥值在本机加密保存。",
                                    "Enter로 전체 값을 붙여넣고 Shift+Enter로 복사합니다. 값은 이 기기에 암호화되어 저장됩니다.",
                                )),
                        )
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.pick("Copy secret", "値をコピー", "复制密钥", "시크릿 복사")
                            } else {
                                t.pick("Paste secret", "値を貼り付け", "粘贴密钥", "시크릿 붙여넣기")
                            };
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap_2()
                                .text_xs()
                                .child(
                                    chrome::button(
                                        "secret-paste-btn",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    })),
                                )
                                .when(!copies, |el| {
                                    el.child(
                                        chrome::button(
                                            "secret-copy-btn",
                                            icons::COPY,
                                            t.pick("Copy only", "値をコピー", "复制密钥", "시크릿 복사"),
                                            Some("Shift+Enter"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    chrome::button(
                                        "secret-reveal-btn",
                                        if revealed_val.is_some() { icons::EYE_OFF } else { icons::EYE },
                                        if revealed_val.is_some() {
                                            t.pick("Hide", "隠す", "隐藏", "숨기기")
                                        } else {
                                            t.pick("Reveal (3s)", "3秒表示", "显示 3 秒", "3초간 보기")
                                        },
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this
                                            .revealed_secret
                                            .as_ref()
                                            .is_some_and(|(rid, _)| *rid == sec_id)
                                        {
                                            this.revealed_secret = None;
                                            cx.notify();
                                        } else if let Some(val) =
                                            backend::reveal_secret_value(sec_id)
                                        {
                                            this.revealed_secret = Some((sec_id, val));
                                            this.show_toast(t.pick("Visible for 3s", "3秒間表示します", "显示 3 秒", "3초간 표시합니다"), cx);
                                            cx.spawn(async move |this, cx| {
                                                cx.background_executor()
                                                    .timer(std::time::Duration::from_secs(3))
                                                    .await;
                                                let _ = this.update(cx, |this, cx| {
                                                    if this
                                                        .revealed_secret
                                                        .as_ref()
                                                        .is_some_and(|(rid, _)| *rid == sec_id)
                                                    {
                                                        this.revealed_secret = None;
                                                        cx.notify();
                                                    }
                                                });
                                            })
                                            .detach();
                                        }
                                    })),
                                )
                                .child(
                                    chrome::button(
                                        "secret-copy-masked-btn",
                                        icons::SHIELD_OUTLINE,
                                        t.pick("Copy masked", "伏せ字でコピー", "复制掩码", "가려진 값 복사"),
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let write = backend::paste_text(
                                            masked_for_copy.clone(),
                                            PasteStrategy::CopyOnly,
                                            this.app.target_window.clone(),
                                        );
                                        this.show_copy_result(write, t.pick("Copied masked preview", "伏せ字でコピーしました", "已复制掩码", "가려진 값을 복사했습니다"), cx);
                                    })),
                                )
                        })
                        .into_any_element();
                }

                if self.app.category == CategoryTab::Shell {
                    let visible = self.app.visible_shell_history();
                    let idx = self.app.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(entry) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.app.shell_loaded {
                            (icons::SYNC, t.loading_shell(), true)
                        } else {
                            (icons::TERMINAL, t.empty_shell(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let cmd_for_snip = entry.command.clone();
                    let title_for_snip: String = entry.command.chars().take(36).collect();
                    let when_label = entry
                        .timestamp_ms
                        .map(|ts| self.l10n().relative_time(now, ts))
                        .unwrap_or_else(|| {
                            self.l10n()
                                .pick("unknown time", "時刻不明", "时间未知", "시간 알 수 없음")
                                .to_string()
                        });
                    let meta = format!("{} · {}x · {}", entry.shell, entry.frequency, when_label);
                    let entry_cwd = entry.cwd.clone();
                    let has_any_cwd = self.app.shell_history.iter().any(|e| e.cwd.is_some());
                    return div()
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
                                        .child(icons::icon_glyph(
                                            icons::TERMINAL,
                                            rgb(0x34D399),
                                        ))
                                        .child(format!(
                                            "{} ({})",
                                            self.l10n().pick("Shell Command", "コマンド", "终端命令", "셸 명령"),
                                            entry.shell
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(meta),
                                ),
                        )
                        .when_some(entry_cwd, |el, cwd| {
                            let display_dir = shorten_display_dir(&cwd);
                            let dir_for_click = cwd.clone();
                            el.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_xs()
                                            .text_color(rgb(palette.foreground))
                                            .child(icons::icon_glyph(
                                                icons::FOLDER,
                                                rgb(0xE0AF68),
                                            ))
                                            .child(display_dir),
                                    )
                                    .child(
                                        chrome::button(
                                            "shell-filter-cwd-btn",
                                            icons::FILTER,
                                            t.pick("Filter dir", "このフォルダーで絞り込む", "按此目录筛选", "이 폴더로 필터링"),
                                            None,
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .px_2()
                                        .py_0p5()
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let query = this.app.query_in_dir(Some(&dir_for_click));
                                            this.set_search_query_text(query, window, cx);
                                        })),
                                    ),
                            )
                        })
                        .when(!has_any_cwd, |el| {
                            el.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(self.inner_alpha())
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick(
                                        "Tip: Add `eval \"$(kopipe shell-init zsh)\"` (or bash/fish) to record working directories.",
                                        "ヒント: `eval \"$(kopipe shell-init zsh)\"`（bash/fish も可）を追加すると作業フォルダーを記録できます。",
                                        "提示：添加 `eval \"$(kopipe shell-init zsh)\"`（或 bash/fish）可记录工作目录。",
                                        "팁: `eval \"$(kopipe shell-init zsh)\"`(또는 bash/fish)을 추가하면 작업 디렉터리를 기록합니다.",
                                    )),
                            )
                        })
                        .child(
                            div()
                                .id(("shell-preview-scroll", idx))
                                .flex_1()
                                .min_h_0()
                                .p_2p5()
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .overflow_y_scroll()
                                .text_sm()
                                .text_color(rgb(palette.foreground))
                                .child(highlight::styled_text_with_romaji(
                                    entry.command,
                                    true,
                                    &self.app.query,
                                    palette,
                                    self.app.config.features.romaji_search,
                                )),
                        )
                        .child({
                            let copies = self.app.default_copies();
                            let primary_icon = if copies { icons::COPY } else { icons::PASTE };
                            let primary_label = if copies {
                                t.copy_btn()
                            } else {
                                t.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                            };
                            div()
                                .h_flex()
                                .flex_wrap()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    chrome::button(
                                        "shell-save-snippet",
                                        icons::SNIPPET,
                                        t.pick("Save as Snippet", "スニペットとして保存", "存为片段", "스니펫으로 저장"),
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_new_snippet_prefilled(
                                            this.app.category,
                                            "Shell",
                                            &title_for_snip,
                                            &cmd_for_snip,
                                            window,
                                            cx,
                                        );
                                    })),
                                )
                                .when(!copies, |el| {
                                    el.child(
                                        chrome::button(
                                            "shell-copy-only",
                                            icons::COPY,
                                            t.copy_btn(),
                                            Some("Shift+Enter"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_index(idx, PasteStrategy::CopyOnly, window, cx);
                                        })),
                                    )
                                })
                                .child(
                                    chrome::button(
                                        "shell-paste-cmd",
                                        primary_icon,
                                        primary_label,
                                        Some("Enter"),
                                        chrome::ButtonTone::Primary,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    })),
                                )
                        })
                        .into_any_element();
                }

                let Some(item) = selected_history_item else {
                    return div().flex_1().into_any_element();
                };
                let img_path = self.image_preview_path(item);
                let parsed_color = if item.kind == ContentKind::Color {
                    item.text_content.as_deref().and_then(parse_color)
                } else {
                    None
                };

                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2p5()
                    .when(compact_preview, |el| el.gap_1p5())
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(
                                        if kopipe_core::is_agent_prompt_or_response(
                                            item.source_app.as_deref(),
                                        ) {
                                            icons::SPARKLE
                                        } else {
                                            icons::content_kind_icon(item.kind)
                                        },
                                        rgb(palette.accent),
                                    ))
                                    .when(item.pinned, |el| {
                                        el.child(pin_icon(rgb(palette.accent)))
                                    })
                                    .child(self.l10n().content_kind(item.kind)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child({
                                        let source = kopipe_app::row_metadata(item, t);
                                        let remote = kopipe_app::remote_hostname(item, &self.app.hostname)
                                            .map(|h| format!("@{h}"));
                                        let base = match remote {
                                            Some(host) if source.is_empty() => host,
                                            Some(host) => format!("{source} · {host}"),
                                            None => source,
                                        };
                                        if !self.expanded_preview || compact_preview {
                                            base
                                        } else {
                                            let uses = self.l10n().use_count(item.use_count);
                                            [base, uses, format_bytes(item.byte_size)].into_iter()
                                                .filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
                                        }
                                    }),
                            )
                            .when(self.app.category.is_active_history(), |el| {
                                let pinned = item.pinned;
                                let pin_hover = if pinned {
                                    hex_alpha(palette.accent, 0.85)
                                } else {
                                    hex_alpha(palette.selection_bg, 0.72)
                                };
                                let edit_hover = hex_alpha(palette.selection_bg, 0.72);
                                el.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("history-pin-btn")
                                                .test_support()
                                                .cursor_pointer()
                                                .rounded_sm()
                                                .p_1()
                                                .when(pinned, |el| el.bg(rgb(palette.accent)))
                                                .hover(move |s| s.bg(pin_hover))
                                                .tooltip(make_tooltip(if pinned {
                                                    t.pick("Unpin (Ctrl+S)", "ピン解除 (Ctrl+S)", "取消固定 (Ctrl+S)", "고정 해제 (Ctrl+S)")
                                                } else {
                                                    t.pick("Pin (Ctrl+S)", "ピン留め (Ctrl+S)", "固定 (Ctrl+S)", "고정 (Ctrl+S)")
                                                }))
                                                .child(icons::icon_glyph(
                                                    icons::PIN,
                                                    rgb(if pinned { palette.background } else { palette.muted }),
                                                ))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_pin(&TogglePin, window, cx);
                                                    window.focus(&this.search_input.focus_handle(cx), cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("history-edit-btn")
                                                .test_support()
                                                .cursor_pointer()
                                                .rounded_sm()
                                                .p_1()
                                                .hover(move |s| s.bg(edit_hover))
                                                .tooltip(make_tooltip(t.pick(
                                                    "Edit (Ctrl+E)", "編集 (Ctrl+E)", "编辑 (Ctrl+E)", "편집 (Ctrl+E)",
                                                )))
                                                .child(icons::icon_glyph(icons::PENCIL, rgb(palette.muted)))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_inline_edit(window, cx);
                                                })),
                                        )
                                        .child(self.pick_button(item.id, cx))
                                        .child(self.move_to_trash_button(item.id, cx)),
                                )
                            }),
                    )
                    .when(self.app.category == CategoryTab::Trash, |el| {
                        el.child(self.trash_buttons(item.id, cx))
                    })
                    .children(parsed_color.clone().map(|base_color| {
                        let (dh, ds, dl) = self.app.color_adjust;
                        let color = base_color.adjust_hsl(dh, ds, dl);
                        let swatch = color.to_u32_rgb();
                        let adjusted = dh.abs() > 0.01 || ds.abs() > 0.01 || dl.abs() > 0.01;
                        div()
                            .v_flex()
                            .gap_2()
                            .p_2p5()
                            .rounded_md()
                            .bg(rgb(palette.background))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w(px(48.0))
                                                    .h(px(48.0))
                                                    .rounded_md()
                                                    .border_1()
                                                    .border_color(rgb(palette.border))
                                                    .bg(rgb(swatch)),
                                            )
                                            .child(
                                                div()
                                                    .v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(palette.foreground))
                                                            .child(color.to_hex()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(palette.muted))
                                                            .child(t.pick(
                                                                "Adjust HSL or click any format to paste",
                                                                "HSL を調整するか、下の形式をクリックして貼り付け",
                                                                "调整 HSL 或点击下方格式粘贴",
                                                                "HSL을 조정하거나 아래 형식을 클릭해 붙여넣기",
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when(adjusted, |el| {
                                        el.child(
                                            action_button_with_icon(
                                                icons::RESTORE,
                                                t.pick("Reset", "リセット", "重置", "초기화"),
                                                false,
                                                palette,
                                                "color-reset",
                                            )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.app.color_adjust = (0.0, 0.0, 0.0);
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .text_xs()
                                    .child(
                                        action_button("H -15°", false, palette, "clr-h-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.0 -= 15.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("H +15°", false, palette, "clr-h-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.0 += 15.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("S -10%", false, palette, "clr-s-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.1 -= 10.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("S +10%", false, palette, "clr-s-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.1 += 10.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("L -8%", false, palette, "clr-l-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.2 -= 8.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("L +8%", false, palette, "clr-l-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.app.color_adjust.2 += 8.0;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .children(ColorFormat::ALL.iter().copied().enumerate().map(|(fi, fmt)| {
                                let formatted = color.format_as(fmt);
                                let paste_val = formatted.clone();
                                let row_hover = hex_alpha(palette.selection_bg, 0.72);
                                let row_active = hex_alpha(palette.selection_bg, 0.95);
                                div()
                                    .id(("color-fmt-row", fi))
                                    .h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(self.surface_alpha())
                                    .border_1()
                                    .border_color(hex_alpha(palette.border, 0.55))
                                    .hover(move |s| s.bg(row_hover))
                                    .active(move |s| s.bg(row_active))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let write = backend::paste_text(
                                            paste_val.clone(),
                                            PasteStrategy::Auto,
                                            this.app.target_window.clone(),
                                        );
                                        this.finish_paste(write, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.accent))
                                            .child(fmt.label()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.foreground))
                                            .child(formatted),
                                    )
                            }))
                    }))
                    .children(img_path.map(|path| {
                        let ocr_path = path.clone();
                        let img_item_id = item.id;
                        let existing_ocr = item.image_text().map(str::to_string);
                        let sensitive_findings = existing_ocr
                            .as_deref()
                            .map(kopipe_core::detect_sensitive_in_ocr)
                            .unwrap_or_default();
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_2()
                            .when(!sensitive_findings.is_empty(), |el| {
                                let warning = format!(
                                    "{}: {}",
                                    t.pick(
                                        "Sensitive content detected in screenshot",
                                        "スクリーンショット内に機密情報を検出しました",
                                        "截图中检测到敏感内容",
                                        "스크린샷에서 민감한 정보가 감지되었습니다",
                                    ),
                                    sensitive_findings.join(", ")
                                );
                                el.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(palette.surface))
                                        .border_1()
                                        .border_color(rgb(0xF59E0B))
                                        .text_xs()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .text_color(rgb(0xF59E0B))
                                                .child(icons::icon_glyph(
                                                    icons::WARN,
                                                    rgb(0xF59E0B),
                                                ))
                                                .child(warning),
                                        )
                                        .child(
                                            action_button_with_icon(
                                                icons::MOSAIC,
                                                t.pick("Blur / Mosaic", "モザイクで隠す", "打码 / 模糊", "모자이크 / 흐리게"),
                                                true,
                                                palette,
                                                "img-auto-blur-btn",
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_inline_edit(window, cx);
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.tool = ImageEditTool::Mosaic;
                                                    cx.notify();
                                                }
                                            })),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("img-preview-zoom")
                                    .map(|el| {
                                        let drag = PictureDrag::Row(Box::new(Picked::Clip(item.clone())));
                                        self.zoom_picture(el, drag, path.clone(), cx)
                                    })
                                    .test_support()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .child(img(path).max_w_full().max_h_full().object_fit(ObjectFit::Contain)),
                            )
                            .when_some(existing_ocr, |el, ocr| {
                                let ocr_len = ocr.chars().count();
                                let ocr_for_copy = ocr.clone();
                                let ocr_for_paste = ocr.clone();
                                el.child(
                                    div()
                                        .v_flex()
                                        .gap_1()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .border_1()
                                        .border_color(rgb(palette.border))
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
                                                        .gap_1()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(palette.accent))
                                                        .child(icons::icon_glyph(
                                                            icons::OCR,
                                                            rgb(palette.accent),
                                                        ))
                                                        .child(match self.l10n().0 {
                                                            UiLanguage::En => format!("OCR ({ocr_len} chars)"),
                                                            UiLanguage::Ja => format!("OCR ({ocr_len} 文字)"),
                                                            UiLanguage::Zh => format!("OCR ({ocr_len} 字)"),
                                                            UiLanguage::Ko => format!("OCR ({ocr_len}자)"),
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .text_xs()
                                                        .child(
                                                            action_button_with_icon(
                                                                icons::COPY,
                                                                self.l10n().copy_ocr_btn(),
                                                                false,
                                                                palette,
                                                                "copy-img-ocr-btn",
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let n =
                                                                        ocr_for_copy.chars().count();
                                                                    let write = backend::paste_text(
                                                                        ocr_for_copy.clone(),
                                                                        PasteStrategy::CopyOnly,
                                                                        this.app.target_window.clone(),
                                                                    );
                                                                    this.show_copy_result(
                                                                        write,
                                                                        format!("{} ({n})", t.pick("Copied OCR text", "OCR テキストをコピーしました", "已复制 OCR 文字", "OCR 텍스트를 복사했습니다")),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            action_button_with_icon(
                                                                icons::PASTE,
                                                                self.l10n().paste_ocr_btn(),
                                                                true,
                                                                palette,
                                                                "paste-img-ocr-btn",
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let write = backend::paste_text(
                                                                        ocr_for_paste.clone(),
                                                                        PasteStrategy::Auto,
                                                                        this.app.target_window.clone(),
                                                                    );
                                                                    this.finish_paste(write, window, cx);
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("img-ocr-preview-scroll")
                                                .max_h(px(92.0))
                                                .overflow_y_scroll()
                                                .text_xs()
                                                .text_color(rgb(palette.foreground))
                                                .child(ocr),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .justify_end()
                                    .gap_2()
                                    .text_xs()
                                    .child(
                                        action_button_with_icon(
                                            icons::OCR,
                                            self.l10n().ocr_extract_btn(),
                                            false,
                                            palette,
                                            "open-img-ocr",
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let p = ocr_path.clone();
                                            let target = this.app.target_window.clone();
                                            let language = UiLanguage::resolve(&this.app.config.ui.language);
                                            this.show_toast(t.pick("Running OCR...", "文字を抽出しています…", "正在识别文字…", "텍스트를 추출하는 중…"), cx);
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move { backend::read_image_text(img_item_id, &p, language) })
                                                    .await;
                                                let _ = this.update(cx, |this, cx| match res {
                                                    Ok(item) if item.image_text().is_some() => {
                                                        this.update_details(&item, cx);
                                                        let text = item.image_text().unwrap_or_default();
                                                        let n = text.chars().count();
                                                        let write = backend::paste_text(
                                                            text.to_owned(),
                                                            PasteStrategy::CopyOnly,
                                                            target,
                                                        );
                                                        this.show_copy_result(
                                                            write,
                                                            format!("{} ({n})", t.pick("OCR text indexed & copied", "抽出した文字をコピーしました", "已复制识别出的文字", "추출한 텍스트를 복사했습니다")),
                                                            cx,
                                                        );
                                                    }
                                                    Ok(_) => this.show_toast(
                                                        t.pick("OCR found no text", "文字が見つかりませんでした", "未识别到文字", "텍스트를 찾지 못했습니다"),
                                                        cx,
                                                    ),
                                                    Err(err) => this.show_toast(
                                                        format!("{}: {err}", t.pick("OCR error", "文字を抽出できませんでした", "识别失败", "텍스트를 추출하지 못했습니다")),
                                                        cx,
                                                    ),
                                                });
                                            })
                                            .detach();
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "preview-img-save-file",
                                            icons::SAVE,
                                            t.save_file(),
                                            Some("Ctrl+Shift+S"),
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_to_file(&this.app.shown_row(), cx);
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "preview-img-to-snippet",
                                            icons::SNIPPET,
                                            t.pick("Snippet", "スニペット", "片段", "스니펫"),
                                            None,
                                            chrome::ButtonTone::Secondary,
                                            palette,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let Some(clip) = this
                                                .app
                                                .active_history_slice()
                                                .iter()
                                                .find(|i| i.id == img_item_id)
                                                .cloned()
                                            else {
                                                return;
                                            };
                                            let Some(hash) = clip.blob_hash.clone() else {
                                                return;
                                            };
                                            let ocr = clip.image_text().unwrap_or("");
                                            let fallback_word = this.l10n().pick("Image", "画像", "图片", "이미지");
                                            let snip_title: String = if !ocr.trim().is_empty() {
                                                ocr.lines().next().unwrap_or(fallback_word).trim().chars().take(36).collect()
                                            } else {
                                                match (clip.image_width, clip.image_height) {
                                                    (Some(w), Some(h)) => format!("{fallback_word} {w}x{h}"),
                                                    _ => fallback_word.to_string(),
                                                }
                                            };
                                            this.open_new_snippet_with_image(
                                                this.app.category,
                                                "",
                                                (&snip_title, ocr),
                                                Some(hash),
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        chrome::button(
                                            "open-img-edit",
                                            icons::PENCIL,
                                            t.pick("Edit Image", "画像を編集", "编辑图片", "이미지 편집"),
                                            Some("Ctrl+E"),
                                            chrome::ButtonTone::Primary,
                                            palette,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_inline_edit(window, cx);
                                        })),
                                    ),
                            )
                    }))
                    .when(item.kind != ContentKind::Image && parsed_color.is_none(), |el| {
                        let item_id = item.id;
                        let preview = self.text_preview.as_ref().expect("selected text preview");
                        let line_count = preview.line_count;
                        let char_count = preview.char_count;
                        let quick_action = |icon, label: &'static str, key: Option<&'static str>, id| {
                            let (caption, shown_key) = if compact_preview { ("", None) } else { (label, key) };
                            chrome::button(id, icon, caption, shown_key, chrome::ButtonTone::Secondary, palette)
                                .when(compact_preview, |el| el.px_1p5().tooltip(make_tooltip(label)))
                        };
                        el.when(item.kind == ContentKind::Url, |el| {
                            el.child(self.link_card(item, compact_preview, cx))
                        })
                        .child({
                            div()
                                .id(preview.scroll_id.clone())
                                .test_support()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_3()
                                .when(compact_preview, |el| el.p_2())
                                .rounded_md()
                                .bg(self.inner_alpha())
                                .text_sm()
                                .child(highlight::styled_text_with_ranges(
                                    preview.text.clone(),
                                    preview.syntax,
                                    palette,
                                    &preview.ranges,
                                ))
                        })
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .when(compact_preview, |el| el.hidden())
                                        .text_color(rgb(palette.muted))
                                        .child({
                                            let count = self.l10n().text_size(line_count, char_count);
                                            if preview.clipped { format!("{count} · Ctrl+R") } else { count }
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .child(
                                            quick_action(icons::READER, t.pick("Read", "閲覧", "阅读", "읽기"), Some("Ctrl+R"), "quick-reader-view")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_reader_view(window, cx);
                                            })),
                                        )
                                        .child(
                                            quick_action(icons::SAVE, self.l10n().save_file(), None, "quick-save-file")
                                            .test_support()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_to_file(&this.app.shown_row(), cx);
                                            })),
                                        )
                                        .when(line_count > 1, |el| {
                                            el.child(
                                                quick_action(icons::SINGLE_LINE, self.l10n().copy_single_line(), None, "quick-single-line")
                                                .when(!compact_preview, |el| {
                                                    el.tooltip(make_tooltip(self.l10n().tip_join_single_line()))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let Some(text) = this.app.history_action_text(item_id) else { return };
                                                    let single_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
                                                    let write = backend::paste_text(
                                                        single_line,
                                                        PasteStrategy::CopyOnly,
                                                        this.app.target_window.clone(),
                                                    );
                                                    this.show_copy_result(write, t.pick("Copied as single line", "1行にまとめてコピーしました", "已复制为单行", "한 줄로 복사했습니다"), cx);
                                                })),
                                            )
                                        })
                                        .when(
                                            kopipe_core::is_agent_prompt_or_response(
                                                item.source_app.as_deref(),
                                            ),
                                            |el| {
                                                el.child(
                                                    quick_action(icons::SPARKLE, self.l10n().promote_template(), Some("Ctrl+T"), "quick-promote-prompt")
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.promote_to_snippet(&this.app.shown_row(), window, cx);
                                                    })),
                                                )
                                            },
                                        )
                                        .child(
                                            quick_action(icons::PACKAGE, t.pick("Bundle", "バンドル", "打包", "번들"), Some("Ctrl+B"), "quick-bundle-agent")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_bundle_action(
                                                    &CreateBundle,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            quick_action(icons::SNIPPET, self.l10n().pick("Snippet", "スニペット", "片段", "스니펫"), None, "quick-to-snippet")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let Some(text) = this.app.history_action_text(item_id) else { return };
                                                let snip_body = text.into_owned();
                                                let snip_title: String = snip_body.lines().next()
                                                    .unwrap_or("Snippet").trim().chars().take(36).collect();
                                                this.open_new_snippet_prefilled(
                                                    this.app.category,
                                                    "",
                                                    &snip_title,
                                                    &snip_body,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    .when(self.expanded_preview && !compact_preview, |el| el.child({
                        let app_name = item
                            .source_app
                            .clone()
                            .unwrap_or_else(|| t.pick("Unknown app", "不明なアプリ", "未知应用", "알 수 없는 앱").to_string());
                        let win_title = item
                            .source_title
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(|s| {
                                let t: String = s.chars().take(28).collect();
                                format!(" · {t}")
                            })
                            .unwrap_or_default();
                        let short_hash: String = item.content_hash.chars().take(8).collect();
                        let mime_first = item
                            .mime_types
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "text/plain".to_string());
                        div()
                            .id("history-preview-details")
                            .test_support()
                            .h_flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(format!(
                                "{app_name}{win_title} · {mime_first} · #{short_hash}"
                            ))
                            .child(self.l10n().relative_time(now, item.created_at_ms))
                    }))
                    .into_any_element()
            }
        }
    }
}

impl Render for KopipeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if (f32::from(window.rem_size()) - self.preview_font_size).abs() > 0.05 {
            apply_font_size_to_window(self.preview_font_size, window, cx);
        }
        if let Some(picker) = &self.insert_picker {
            let root = self.render_insert(picker, window, cx);
            let help = self.keybind_overlay_open.then(|| self.insert_help());
            return self.with_keybind_help(root, help, window, cx);
        }
        if let Some(bundles) = &self.bundle_view {
            let help = self.keybind_overlay_open.then(|| bundles.read(cx).keyboard_help(window, cx));
            let root = div()
                .size_full()
                .font(Font {
                    family: self.ui_font.clone(),
                    fallbacks: Some(self.ui_font_fallbacks()),
                    ..Font::default()
                })
                .child(bundles.clone());
            return self.with_keybind_help(root, help, window, cx);
        }
        self.refresh_history_search(cx);
        self.app.history_selection_lost = false;
        let rows = self.app.visible_rows();
        let visible_len = rows.len();
        let selected_idx = self.app.selected_idx.min(visible_len.saturating_sub(1));
        let palette = self.palette.clone();
        let now = now_ms();

        let t = self.l10n();
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let width_rem = width / self.preview_font_size;
        let compact_toolbar = width_rem < 58.;
        let tight_toolbar = width_rem < 50.;
        let compact_preview = tight_toolbar || f32::from(viewport.height) < self.preview_font_size * 30.;
        let hover_row_bg = hex_alpha(palette.selection_bg, 0.42);
        let hover_btn_bg = hex_alpha(palette.selection_bg, 0.60);
        let simple = self.is_simple();
        let alt_held = window.modifiers().alt;
        let history_idx = match &rows {
            ListRows::History(indices) => indices.get(selected_idx).copied(),
            _ => None,
        };
        let selecting = !self.selection().is_empty() && matches!(self.right_mode, RightPaneMode::Preview);
        let help = self.keybind_overlay_open.then(|| {
            if self.pending_discard.is_some() {
                self.discard_help()
            } else if let Some(prompt) = &self.pending_purge {
                self.purge_help(prompt)
            } else {
                self.keyboard_help(&rows, window, cx)
            }
        });
        if !simple {
            self.prepare_text_preview(history_idx);
        }
        let right_pane_content = (!simple).then(|| {
            let selected = history_idx.map(|i| &self.app.active_history_slice()[i]);
            let entry = match &rows {
                ListRows::Timeline(entries) => entries.get(selected_idx).map(|entry| (selected_idx, entry)),
                _ => None,
            };
            self.render_right_pane(now, selected, entry, compact_preview, cx)
        });

        let is_reversed = self.app.layout_direction.is_reversed();
        let use_virtual_list = visible_len > kopipe_app::STATIC_ROWS;
        let offset = kopipe_core::local_utc_offset_ms();
        let date_of = move |ts: i64| date_bucket(now + offset, ts + offset);
        let show_dates = visible_len > 1 && (!simple || self.app.query.trim().is_empty()) && match &rows {
            ListRows::History(indices) => {
                let source = self.app.active_history_slice();
                let first = date_of(source[indices[0]].last_used_at_ms);
                self.app.saved_above || indices.iter().skip(1).any(|&i| date_of(source[i].last_used_at_ms) != first)
            }
            ListRows::Timeline(entries) => {
                let first = date_of(entries[0].timestamp_ms);
                entries.iter().skip(1).any(|e| date_of(e.timestamp_ms) != first)
            }
            _ => false,
        };
        let render_row = move |this: &Self, idx: usize, cx: &Context<Self>| {
            let palette = &this.palette;
            let number = this.selection_number(&rows, idx);
            let is_selected = idx == selected_idx;
            let row_bg = match number {
                Some(_) if !is_selected => hover_row_bg,
                // The list paints the selected row's background, see `SelectionBar`.
                _ => transparent_black().into(),
            };
            let mark = |borders: Edges<Pixels>, radius: f32| {
                is_selected.then(|| this.selection_bar.mark(borders, rems(radius)))
            };
            let quick_num_badge = |idx: usize| {
                (alt_held && idx < 9 && !selecting).then(|| {
                    let key = if cfg!(target_os = "macos") {
                        format!("⌥{}", idx + 1)
                    } else {
                        format!("Alt+{}", idx + 1)
                    };
                    chrome::kbd_chip(&key, false, palette)
                        .id(("row-number", idx))
                        .test_support()
                })
            };
            let romaji = this.app.config.features.romaji_search;
            let row_fg = rgb(if is_selected { palette.selection_fg } else { palette.foreground });
            match &rows {
                ListRows::Snippets(indices) => {
                    let Some(snip) = this.app.snippets.snippets.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let body_preview = snip.body.replace(['\n', '\r', '\t'], " ");
                    let snip_title_el = highlight::match_text(
                        snip.title.clone(),
                        &this.app.query,
                        palette,
                        romaji,
                        is_selected,
                    );
                    let body_el = if snip.is_image() && snip.body.trim().is_empty() {
                        this.l10n()
                            .pick("Image snippet", "画像スニペット", "图片片段", "이미지 스니펫")
                            .into_any_element()
                    } else {
                        highlight::match_text(body_preview, &this.app.query, palette, romaji, false)
                    };
                    div()
                        .id(("snip-row", idx))
                        .test_support()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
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
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .children(this.select_mark(number))
                                        .child(icons::icon_glyph(
                                            if snip.is_image() { icons::IMAGE } else { icons::SNIPPET },
                                            rgb(palette.accent),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(snip_title_el),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .children(this.folder_tag(snip))
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(body_el),
                        )
                        .into_any_element()
                }
                ListRows::Files(indices) => {
                    let Some(file) = this.app.recent_files.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let meta = format!(
                        "{} · {} · {}",
                        file.folder_label,
                        format_bytes(file.byte_size),
                        this.l10n().relative_time(now, file.modified_ms),
                    );
                    let (f_icon, f_icon_color) = icons::file_icon(&file.file_name, file.is_image, palette);
                    let file_thumb = (file.is_image && file.path.exists()).then(|| file.path.clone());
                    let ext_badge = file
                        .file_name
                        .rsplit('.')
                        .next()
                        .filter(|e| *e != file.file_name && e.len() <= 5)
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| if file.is_image { "IMG" } else { "FILE" }.to_string());
                    let file_name_el = highlight::match_text(
                        file.file_name.clone(),
                        &this.app.query,
                        palette,
                        romaji,
                        is_selected,
                    );
                    div()
                        .id(("file-row", idx))
                        .map(|el| this.drag_row(el, &rows, idx, cx))
                        .test_support()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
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
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .children(this.select_mark(number))
                                        .children(file_thumb.clone().map(|p| {
                                            div()
                                                .flex_shrink_0()
                                                .w(px(30.0))
                                                .h(px(20.0))
                                                .rounded_sm()
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(rgb(palette.border))
                                                .child(
                                                    img(p)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                )
                                        }))
                                        .when(file_thumb.is_none(), |el| {
                                            el.child(icons::icon_glyph(f_icon, f_icon_color))
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(file_name_el),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .px_1()
                                                .rounded_sm()
                                                .bg(this.inner_alpha())
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ext_badge),
                                        )
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::Timeline(timeline) => {
                    let entry = &timeline[idx];
                    let bucket = date_of(entry.timestamp_ms);
                    let first_visual = if is_reversed { idx + 1 == visible_len } else { idx == 0 };
                    let sep_label = if show_dates {
                        let neighbor_bucket = if is_reversed {
                            (idx + 1 < visible_len)
                                .then(|| date_of(timeline[idx + 1].timestamp_ms))
                        } else {
                            (idx > 0).then(|| date_of(timeline[idx - 1].timestamp_ms))
                        };
                        (neighbor_bucket != Some(bucket)).then(|| date_bucket_label(bucket, t))
                    } else {
                        None
                    };
                    let (badge_icon, badge, badge_color) = match entry.source {
                        TimelineSource::Clipboard => (icons::CLIPBOARD, t.pick("Copy", "コピー", "复制", "복사"), rgb(palette.accent)),
                        TimelineSource::Shell => (icons::TERMINAL, t.pick("Command", "コマンド", "命令", "명령"), rgb(palette.success())),
                    };
                    let preview = entry.text.lines().next().unwrap_or("").trim().to_string();
                    let preview_el = highlight::match_text(preview, &this.app.query, palette, romaji, is_selected);
                    let meta = format!(
                        "{} · {}",
                        entry.origin,
                        this.l10n().relative_time(now, entry.timestamp_ms)
                    );
                    div()
                        .id(("timeline-row", idx))
                        .flex_shrink_0()
                        .w_full()
                        .v_flex()
                        .gap_1()
                        .when_some(sep_label, |el, label| {
                            el.child(render_date_separator(label, first_visual, palette))
                        })
                        .child(
                            div()
                                .id(("timeline-row-body", idx))
                                .map(|el| this.drag_row(el, &rows, idx, cx))
                                .test_support()
                                .v_flex()
                                .gap_1()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .relative()
                                .bg(row_bg)
                                .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                                .border_l_2()
                                .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                                .text_color(row_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                    this.click_row(idx, ev.click_count() >= 2, ev, window, cx);
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_sm()
                                        .children(this.select_mark(number))
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(this.inner_alpha())
                                                .text_xs()
                                                .text_color(badge_color)
                                                .child(icons::icon_glyph(badge_icon, badge_color))
                                                .child(badge),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(preview_el),
                                        )
                                        .children(quick_num_badge(idx)),
                                )
                                .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta)),
                        )
                        .into_any_element()
                }
                ListRows::Secrets(indices) => {
                    let Some(sec) = this.app.secrets.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let detector = if sec.detector == "manual" {
                        t.pick("Manual", "手動", "手动", "직접 추가")
                    } else {
                        &sec.detector
                    };
                    let meta = format!("{detector} · {}", sec.masked_preview);
                    let sec_label_el = highlight::match_literal(
                        sec.label.clone(),
                        &this.app.query,
                        palette,
                        is_selected,
                    );
                    div()
                        .id(("secret-row", idx))
                        .test_support()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                        }))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .text_sm()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .font_weight(if is_selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                        .child(icons::icon_glyph(
                                            icons::KEY,
                                            rgb(palette.accent),
                                        ))
                                        .child(div().flex_1().min_w_0().truncate().child(sec_label_el)),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .when(sec.pinned, |el| el.child(pin_icon(rgb(palette.accent))))
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::Shell(indices) => {
                    let Some(entry) = this.app.shell_history.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let single_line = entry.command.replace(['\n', '\r', '\t'], " ").trim().to_string();
                    let when = entry
                        .timestamp_ms
                        .map(|ts| this.l10n().relative_time(now, ts))
                        .unwrap_or_else(|| "-".to_string());
                    let meta = match entry.cwd.as_deref() {
                        Some(cwd) => format!(
                            "{} · {} · {}x · {}",
                            shorten_display_dir(cwd),
                            entry.shell,
                            entry.frequency,
                            when
                        ),
                        None => format!("{} · {}x · {}", entry.shell, entry.frequency, when),
                    };
                    let cmd_el = highlight::match_text(single_line, &this.app.query, palette, romaji, is_selected);
                    div()
                        .id(("shell-row", idx))
                        .test_support()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_0p5()
                        .px_2p5()
                        .py_1p5()
                        .relative()
                        .rounded_md()
                        .border_l_2()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .children(mark(Edges { left: px(2.), ..Default::default() }, 0.375))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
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
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .children(this.select_mark(number))
                                        .child(icons::icon_glyph(
                                            icons::TERMINAL,
                                            rgb(palette.success()),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                .child(cmd_el),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(entry.shell.clone()),
                                        )
                                        .children(quick_num_badge(idx)),
                                ),
                        )
                        .child(div().truncate().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::History(history_indices) => {
                    let source = this.app.active_history_slice();
                    let Some(item) = source.get(history_indices[idx]) else {
                        return div().into_any_element();
                    };
                    let heading = |idx: usize| {
                        let item = &source[history_indices[idx]];
                        if this.app.saved_above && is_saved(item) {
                            t.tab_label(if item.paste_later { "later" } else { "pinned" })
                        } else {
                            date_bucket_label(date_of(item.last_used_at_ms), t)
                        }
                    };
                    let first_visual = if is_reversed { idx + 1 == visible_len } else { idx == 0 };
                    let sep_label = show_dates.then(|| heading(idx)).filter(|label| {
                        let above = if is_reversed { Some(idx + 1).filter(|i| *i < visible_len) } else { idx.checked_sub(1) };
                        above.map_or(!simple || this.app.saved_above, |above| heading(above) != *label)
                    });
                    let title = this.history_row_title(item);
                    let title_el = if !this.app.query.trim().is_empty() {
                        highlight::styled_text_with_romaji(
                            title, false, &this.app.query, palette, this.app.config.features.romaji_search,
                        )
                    } else {
                        title.into_any_element()
                    };
                    let color_dot = if item.kind == ContentKind::Color {
                        item.text_content
                            .as_deref()
                            .and_then(parse_color)
                            .map(|c| c.to_u32_rgb())
                    } else {
                        None
                    };
                    let thumb_path = if item.kind == ContentKind::Image {
                        item.blob_hash
                            .as_deref()
                            .map(|h| this.blob_path_for(h))
                            .filter(|p| p.exists())
                    } else {
                        None
                    };
                    let is_prompt =
                        kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref());
                    let (kind_icon, kind_color) = if is_prompt {
                        (icons::SPARKLE, rgb(if palette.is_light() { 0x6D28D9 } else { 0xA78BFA }))
                    } else {
                        (
                            icons::content_kind_icon(item.kind),
                            icons::content_kind_color(item.kind, palette),
                        )
                    };
                    let item_id = item.id;
                    let address = kopipe_app::address_under_title(item).filter(|_| simple).map(|address| {
                        highlight::styled_text_with_romaji(
                            address, false, &this.app.query, palette, this.app.config.features.romaji_search,
                        )
                    });
                    let show_number = alt_held && idx < 9 && !this.app.history_pending() && !selecting;
                    let remote_host = kopipe_app::remote_hostname(item, &this.app.hostname)
                        .map(|h| format!("@{h}"));
                    let ago = || {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(if is_selected { palette.selection_fg } else { palette.muted }))
                            .child(t.relative_time(now, item.last_used_at_ms))
                    };
                    // Icons and colours share one column, so that the titles start at the same place.
                    let lead = rems(1.5);
                    let (thumb_w, thumb_h) = if simple { (64., 40.) } else { (48., 30.) };
                    div()
                        .id(("history-row", idx))
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_1()
                        .when_some(sep_label, |el, label| {
                            el.child(render_date_separator(label, first_visual, palette))
                        })
                        .child(
                            div()
                                .id(("history-row-body", idx))
                                .map(|el| this.drag_row(el, &rows, idx, cx))
                                .test_support()
                                .w_full()
                                .min_w_0()
                                .v_flex()
                                .gap_0p5()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .relative()
                                .bg(row_bg)
                                .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                                .border_1()
                                .border_l_2()
                                .children(mark(Edges { left: px(2.), ..Edges::all(px(1.)) }, 0.375))
                                .text_color(row_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                    let Some(idx) = this.app.visible_history().iter().position(|row| row.id == item_id) else {
                                        return;
                                    };
                                    this.click_row(idx, this.app.selected_idx == idx, event, window, cx);
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .text_base()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .children(this.select_mark(number))
                                                .children(color_dot.map(|hex| {
                                                    div().flex().flex_shrink_0().justify_center().w(lead).child(
                                                        div()
                                                            .size(rems(1.1))
                                                            .rounded_full()
                                                            .border_1()
                                                            .border_color(rgb(palette.border))
                                                            .bg(rgb(hex)),
                                                    )
                                                }))
                                                .children(thumb_path.clone().map(|p| {
                                                    div()
                                                        .flex_shrink_0()
                                                        .w(px(thumb_w))
                                                        .h(px(thumb_h))
                                                        .rounded_sm()
                                                        .overflow_hidden()
                                                        .border_1()
                                                        .border_color(rgb(palette.border))
                                                        .child(
                                                            img(p)
                                                                .size_full()
                                                                .object_fit(ObjectFit::Cover),
                                                        )
                                                }))
                                                .when(
                                                    color_dot.is_none() && thumb_path.is_none(),
                                                    |el| {
                                                        el.child(
                                                            div()
                                                                .flex()
                                                                .flex_shrink_0()
                                                                .items_center()
                                                                .justify_center()
                                                                .size(lead)
                                                                .text_color(kind_color)
                                                                .text_lg()
                                                                .child(kind_icon),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .when(address.is_none(), |el| el.flex_1())
                                                        .min_w_0()
                                                        .truncate()
                                                        .when(item.kind == ContentKind::Url && item.link_title().is_none(), |el| el.text_ellipsis_middle())
                                                        .when(is_selected, |el| el.font_weight(FontWeight::SEMIBOLD))
                                                        .child(title_el),
                                                )
                                                .children(address.map(|address| {
                                                    div()
                                                        .flex_1()
                                                        .min_w(rems(5.))
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(rgb(palette.muted))
                                                        .child(address)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1p5()
                                                .when(item.pinned, |el| {
                                                    el.child(pin_icon(rgb(palette.accent)))
                                                })
                                                .when_some(remote_host, |el, host| {
                                                    el.child(
                                                        div()
                                                            .id(("row-remote-host", idx))
                                                            .test_support()
                                                            .flex_shrink_0()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(hex_alpha(palette.border, 0.35))
                                                            .text_xs()
                                                            .text_color(rgb(if is_selected {
                                                                palette.selection_fg
                                                            } else {
                                                                palette.muted
                                                            }))
                                                            .max_w(px(110.0))
                                                            .truncate()
                                                            .child(host),
                                                    )
                                                })
                                                .when(!show_number, |el| el.child(ago()))
                                                .when(show_number, |el| {
                                                    let key = if cfg!(target_os = "macos") {
                                                        format!("⌥{}", idx + 1)
                                                    } else {
                                                        format!("Alt+{}", idx + 1)
                                                    };
                                                    el.child(
                                                        chrome::kbd_chip(&key, false, palette)
                                                            .id(("row-number", idx))
                                                            .test_support(),
                                                    )
                                                }),
                                        ),
                                ),
                        )
                        .into_any_element()
                }
            }
        };
        let logical_index = move |visual| if is_reversed { visible_len - 1 - visual } else { visual };
        let left_rows: Vec<AnyElement> = if use_virtual_list {
            if self.virtual_list.item_count() != visible_len {
                self.sync_virtual_list(self.app.selected_idx, visible_len);
            }
            let render = cx.processor(move |this, visual: usize, _, cx| {
                render_row(this, logical_index(visual), cx)
            });
            vec![gpui_kit::list(self.virtual_list.clone(), render).size_full().into_any_element()]
        } else {
            (0..visible_len).map(|i| render_row(self, logical_index(i), cx)).collect()
        };

        let search_bar: AnyElement = if simple { self.simple_search_bar(cx) } else { div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .h_flex()
            .items_center()
            .gap_2()
            .child(self.search_box())
            .when(!self.app.query.is_empty(), |el| {
                el.child(
                    div()
                        .id("clear-search-btn")
                        .flex_shrink_0()
                        .px_1p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.surface))
                        .hover(move |s| s.bg(hover_btn_bg))
                        .text_color(rgb(palette.muted))
                        .text_xs()
                        .cursor_pointer()
                        .tooltip(make_tooltip(self.l10n().pick(
                            "Clear search (Esc)",
                            "検索をクリア (Esc)",
                            "清空搜索 (Esc)",
                            "검색 지우기 (Esc)",
                        )))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.set_search_query_text(String::new(), window, cx);
                        }))
                        .child(icons::icon_glyph(icons::CLOSE, rgb(palette.muted))),
                )
            })
            .child(
                div()
                    .id("toggle-search-help-btn")
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.search_help_open {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.surface)
                    })
                    .when(!self.search_help_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.search_help_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_search_filters()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.search_help_open = !this.search_help_open;
                        cx.notify();
                    }))
                    .child(icons::icon_glyph(
                        icons::FILTER,
                        if self.search_help_open {
                            rgb(palette.background)
                        } else {
                            rgb(palette.muted)
                        },
                    ).text_base()),
            )
            .when(
                !matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Files | CategoryTab::Later)
                    && (self.app.category != CategoryTab::Shell || self.app.active_shell_cwd.is_some()),
                |el| el.child(self.scope_pill(compact_toolbar, tight_toolbar, cx)),
            )
            .when(self.app.category == CategoryTab::Colors, |el| {
                el.child(
                    chrome::button(
                        "pick-color-btn",
                        icons::EYEDROPPER,
                        t.pick("Pick Color", "色を取得", "取色", "색상 추출"),
                        None,
                        chrome::ButtonTone::Primary,
                        &palette,
                    )
                    .px_2()
                    .py_1()
                    .text_xs()
                    .tooltip(make_tooltip(t.pick(
                        "Pick Color (Ctrl+K)", "画面の色を取得 (Ctrl+K)", "屏幕取色 (Ctrl+K)", "화면 색상 추출 (Ctrl+K)",
                    )))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pick_color_action(&PickColor, window, cx);
                    })),
                )
            })
            .when(
                matches!(
                    self.app.category,
                    CategoryTab::Snippets | CategoryTab::Later | CategoryTab::Secrets | CategoryTab::Prompts
                ) && matches!(self.right_mode, RightPaneMode::Preview),
                |el| {
                    el.child(
                        chrome::button(
                            "new-item-btn",
                            icons::PLUS,
                            t.pick("New", "新規", "新建", "새로 만들기"),
                            None,
                            chrome::ButtonTone::Primary,
                            &palette,
                        )
                        .px_2()
                        .py_1()
                        .text_xs()
                        .tooltip(make_tooltip(t.pick(
                            "Create new item (Ctrl+Shift+A)",
                            "新規作成 (Ctrl+Shift+A)",
                            "新建项目 (Ctrl+Shift+A)",
                            "새 항목 만들기 (Ctrl+Shift+A)",
                        )))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_snippet_action(&NewSnippet, window, cx);
                        })),
                    )
                },
            )
            .when_else(self.draft_changed(cx), |el| el.child(
                div()
                    .id("draft-unsaved")
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.accent))
                    .child(t.pick("● Unsaved", "● 未保存", "● 未保存", "● 저장 안 됨"))
                    .test_support()
            ), |el| el.child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .when(tight_toolbar, |el| el.hidden())
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .opacity(0.75)
                            .child(if self.app.history_pending() {
                                format!("{visible_len} …")
                            } else if self.app.category.is_active_history() && self.app.current_search().is_some() {
                                visible_len.to_string()
                            } else {
                                format!("{visible_len}/{}", self.app.tab_item_count(self.app.category))
                            }),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(rgb(palette.border))
                            .opacity(0.6),
                    )
            ))
            .when(self.expanded_preview || (!tight_toolbar && !compact_toolbar && matches!(self.right_mode, RightPaneMode::Preview)), |el| el.child(
                div()
                    .id("toggle-expand-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.expanded_preview {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.expanded_preview { palette.accent } else { palette.border }, 0.7))
                    .when(!self.expanded_preview, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.expanded_preview {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar && !self.expanded_preview, |el| el.hidden())
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_expand()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_expand_preview(&ToggleExpandPreview, window, cx);
                    }))
                    .child(if self.expanded_preview {
                        icons::COLLAPSE
                    } else {
                        icons::EXPAND
                    }),
            ))
            .when(self.compact_mode || (!tight_toolbar && !compact_toolbar && matches!(self.right_mode, RightPaneMode::Preview)), |el| el.child(
                div()
                    .id("toggle-compact-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.compact_mode {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.compact_mode { palette.accent } else { palette.border }, 0.7))
                    .when(!self.compact_mode, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.compact_mode {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar && !self.compact_mode, |el| el.hidden())
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_compact()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_compact_mode(&ToggleCompactMode, window, cx);
                    }))
                    .child(if self.compact_mode {
                        icons::LIST_VIEW
                    } else {
                        icons::SPLIT_PANE
                    }),
            ))
            .when(self.app.one_hand_paste_armed, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.accent))
                        .text_color(rgb(palette.background))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icons::icon_glyph(icons::FLASH, rgb(palette.background)))
                        .child(t.release_alt_to_paste()),
                )
            })
            .child(
                div()
                    .id("saved-bundles-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(hex_alpha(palette.border, 0.7))
                    .hover(move |s| s.bg(hover_btn_bg))
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.saved_bundles()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_bundles(&OpenBundles, window, cx);
                    }))
                    .child(icons::icon_glyph(icons::PACKAGE, rgb(palette.muted)).text_base()).test_support(),
            )
            .child(
                div()
                    .id("open-palette-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.command_palette.is_some() {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.command_palette.is_some() { palette.accent } else { palette.border }, 0.7))
                    .when(self.command_palette.is_none(), |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.command_palette.is_some() {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_palette()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_command_palette(window, cx);
                    }))
                    .child(icons::icon_glyph(icons::COMMAND, rgb(if self.command_palette.is_some() { palette.background } else { palette.foreground })).text_base()),
            )
            .child(
                div()
                    .id("open-keybind-help-btn")
                    .test_support()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.keybind_overlay_open {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.keybind_overlay_open { palette.accent } else { palette.border }, 0.7))
                    .when(!self.keybind_overlay_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.keybind_overlay_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_help()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_keybind_overlay(cx);
                    }))
                    .child(icons::icon_glyph(icons::KEYBOARD, rgb(if self.keybind_overlay_open { palette.background } else { palette.muted })).text_base()),
            )
            .child(
                div()
                    .id("open-settings-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.settings_open {
                        rgb(palette.accent)
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(hex_alpha(if self.settings_open { palette.accent } else { palette.border }, 0.7))
                    .when(!self.settings_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.settings_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_settings()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_settings(&OpenSettings, window, cx);
                    }))
                    .child(icons::icon_glyph(icons::SETTINGS, rgb(if self.settings_open { palette.background } else { palette.muted })).text_base()),
            )
            .child(self.recording_pill(cx))
            .into_any_element() };

        let approval_banner: Option<AnyElement> = self.pending_approval.clone().map(|req| {
            let has_reason = req.reason.as_deref().is_some_and(|r| !r.trim().is_empty());
            let reason_text = req
                .reason
                .clone()
                .unwrap_or_else(|| t.pick("No reason provided", "理由の記載なし", "未提供理由", "사유 없음").to_string());
            div()
                .v_flex()
                .gap_2()
                .p_3()
                .rounded_lg()
                .bg(rgb(palette.surface))
                .border_1()
                .border_color(rgb(palette.accent))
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
                                .text_color(rgb(palette.accent))
                                .child(icons::icon_glyph(
                                    icons::SHIELD_KEY,
                                    rgb(palette.accent),
                                ))
                                .child(format!(
                                    "{} · {}",
                                    t.pick("MCP secret access request", "MCP からのシークレット使用要求", "MCP 密钥访问请求", "MCP 시크릿 접근 요청"),
                                    req.requester
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(req.masked_preview.clone()),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.foreground))
                        .child(format!("{} — {}", req.secret_label, reason_text)),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_2()
                        .text_xs()
                        .child(
                            chrome::button(
                                "approve-once-btn",
                                icons::CHECK,
                                t.allow_once(),
                                None,
                                chrome::ButtonTone::Primary,
                                &palette,
                            )
                            .font_weight(FontWeight::SEMIBOLD)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("once", window, cx);
                            }))
                            .test_support(),
                        )
                        .child(
                            chrome::button(
                                "approve-15m-btn",
                                "",
                                t.allow_15m(),
                                None,
                                chrome::ButtonTone::Secondary,
                                &palette,
                            )
                            .text_color(rgb(palette.accent))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("15m", window, cx);
                            }))
                            .test_support(),
                        )
                        .when(has_reason, |el| {
                            el.child(
                                chrome::button(
                                    "approve-cmd-btn",
                                    "",
                                    t.allow_command(),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    &palette,
                                )
                                .text_color(rgb(palette.accent))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.decide_approval("command", window, cx);
                                }))
                                .test_support(),
                            )
                        })
                        .child(
                            chrome::button(
                                "approve-session-btn",
                                "",
                                t.allow_session(),
                                None,
                                chrome::ButtonTone::Secondary,
                                &palette,
                            )
                            .text_color(rgb(palette.accent))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("session", window, cx);
                            }))
                            .test_support(),
                        )
                        .child(
                            chrome::button(
                                "deny-secret-btn",
                                icons::CLOSE,
                                t.deny(),
                                None,
                                chrome::ButtonTone::Danger,
                                &palette,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.decide_approval("deny", window, cx);
                            }))
                            .test_support(),
                        ),
                )
                .into_any_element()
        });

        let mut body_sections: Vec<AnyElement> = Vec::with_capacity(5);
        if self.settings_open {
            if let Some(banner) = approval_banner {
                body_sections.push(banner);
            }
            body_sections.push(self.render_settings_view(cx));
        } else {
            let view_opacity = self.view_opacity(window, cx);
            let category_tabs = (!simple).then(|| div().opacity(view_opacity).child(self.category_tabs(width, alt_held, cx)).into_any_element());

            let key_bar = if selecting {
                Some(self.selection_bar(cx))
            } else {
                let shown = !compact_preview && matches!(self.right_mode, RightPaneMode::Preview);
                (simple || shown).then(|| self.key_hints(cx))
            };

            let hide_right =
                simple || self.compact_mode && matches!(self.right_mode, RightPaneMode::Preview);
            let hide_left = matches!(
                self.right_mode,
                RightPaneMode::InlineImageEdit(_)
                    | RightPaneMode::InlineTextEdit { .. }
                    | RightPaneMode::NewHistoryForm { .. }
            ) || (self.expanded_preview && matches!(self.right_mode, RightPaneMode::Preview));

            let show_guide = visible_len == 0
                && !selecting
                && self.show_empty_guide()
                && matches!(self.right_mode, RightPaneMode::Preview);
            let main_panes: AnyElement = div()
                .opacity(view_opacity)
                .h_flex()
                .flex_1()
                .min_h_0()
                .gap_3()
                .when(show_guide, |el| el.child(self.empty_results(cx)))
                .when(!show_guide && !hide_left, |el| {
                    el.child(
                        div()
                            .id("left-list-scroll")
                            .relative()
                            .track_scroll(&self.list_scroll)
                            .v_flex()
                            .when(hide_right, |el| el.flex_1().min_w_0())
                            .when(!hide_right, |el| {
                                let left_w = (width * 0.38).clamp(210.0, 480.0);
                                el.w(px(left_w))
                            })
                            .h_full()
                            .when(!simple, |el| {
                                el.rounded_lg()
                                    .bg(self.surface_alpha())
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .p_1p5()
                                    .gap_1()
                            })
                            .when(!use_virtual_list, |el| el.overflow_y_scroll())
                            .when(visible_len == 0, |el| {
                                let (icon, msg, loading) = match self.app.category {
                                    CategoryTab::Trash if matches!(self.app.trash_load, kopipe_app::Load::Failed) => {
                                        (icons::TRASH, t.pick("Could not load Bin", "ゴミ箱を読み込めませんでした", "无法加载回收站", "휴지통을 불러오지 못했습니다"), false)
                                    }
                                    CategoryTab::Trash if !matches!(self.app.trash_load, kopipe_app::Load::Ready) => {
                                        (icons::SYNC, t.pick("Loading Bin…", "ゴミ箱を読み込み中…", "正在加载回收站…", "휴지통을 불러오는 중…"), true)
                                    }
                                    _ if self.app.history_pending() => {
                                        (icons::SYNC, t.pick("Searching…", "検索中…", "搜索中…", "검색 중…"), true)
                                    }
                                    CategoryTab::Files if !self.app.files_loaded => {
                                        (icons::SYNC, t.loading_files(), true)
                                    }
                                    CategoryTab::Shell if !self.app.shell_loaded => {
                                        (icons::SYNC, t.loading_shell(), true)
                                    }
                                    CategoryTab::Secrets if !self.app.secrets_loaded => {
                                        (icons::SYNC, t.loading_secrets(), true)
                                    }
                                    CategoryTab::Snippets => {
                                        (icons::SNIPPET, t.empty_snippets(), false)
                                    }
                                    CategoryTab::Files => (icons::FOLDER, t.empty_files(), false),
                                    CategoryTab::Shell => (icons::TERMINAL, t.empty_shell(), false),
                                    CategoryTab::Secrets => {
                                        (icons::LOCK, t.empty_secrets(), false)
                                    }
                                    CategoryTab::Timeline if !self.app.history_loaded || !self.app.shell_loaded => {
                                        (icons::SYNC, t.loading_shell(), true)
                                    }
                                    CategoryTab::Timeline => {
                                        (icons::HISTORY, t.empty_timeline(), false)
                                    }
                                    CategoryTab::Trash if self.app.query.trim().is_empty() =>
                                        (icons::TRASH, t.pick("Bin is empty", "ゴミ箱は空です", "回收站为空", "휴지통이 비어 있습니다"), false),
                                    _ => (icons::SEARCH, t.empty_no_match(), false),
                                };
                                el.items_center().justify_center().child(
                                    render_empty_state(icon, msg, loading, &palette),
                                )
                            })
                            .map(|el| {
                                let room = simple.then(|| self.simple_preview(self.app.active_history_slice().get(history_idx?)?)).flatten();
                                let el = el.child(self.selection_bar.paint(
                                    motion::ListKey { category: self.app.category, simple, len: visible_len, query: self.app.query.clone() },
                                    selected_idx,
                                    simple_view::selected_row_bg(self.selection_alpha(), &palette),
                                    rgb(palette.accent),
                                ));
                                if !is_reversed {
                                    return el.children(left_rows).children(room);
                                }
                                let spacer = visible_len > 0 && !use_virtual_list;
                                el.children(room.or_else(|| spacer.then(|| div().flex_1().min_h_0().into_any_element())))
                                    .children(left_rows)
                            }),
                    )
                })
                // Right preview / edit / variable pane
                .when(!show_guide && !hide_right, |el| {
                    el.child(
                        div()
                            .v_flex()
                            .flex_1()
                            .h_full()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .p_3()
                            .when(compact_preview, |el| el.p_2())
                            .overflow_hidden()
                            .when(selecting, |el| el.gap_2().child(self.selection_tray(compact_preview, cx)))
                            // A small window has room for the selection or one clip, not for both.
                            .when(!selecting || !compact_preview, |el| el.children(right_pane_content)),
                    )
                })
                .into_any_element();

            let search_help_bar: Option<AnyElement> = self.search_help_open.then(|| {
                let h_today = t.pick("today", "今日", "今天", "오늘");
                let h_before = t.pick("before", "以前", "之前", "이전");
                let h_dir = t.pick("directory", "フォルダー", "目录", "폴더");
                let h_len = t.pick("length", "文字数", "长度", "길이");
                let h_app = t.pick("app", "アプリ", "应用", "앱");
                let h_host = t.pick("host", "マシン", "主机", "호스트");
                let h_kind = t.pick("kind", "種類", "类型", "종류");
                let h_uses = t.pick("uses", "回数", "次数", "사용");
                let chips: Vec<(&str, &str)> = if self.app.category == CategoryTab::Shell {
                    vec![
                        ("after:today", h_today),
                        ("after:24h", "24h"),
                        ("after:7d", "7d"),
                        ("after:30d", "30d"),
                        ("before:1d", h_before),
                        ("dir:", h_dir),
                        ("len:>20", h_len),
                    ]
                } else {
                    vec![
                        ("after:today", h_today),
                        ("after:24h", "24h"),
                        ("after:7d", "7d"),
                        ("after:30d", "30d"),
                        ("before:1d", h_before),
                        ("app:", h_app),
                        ("host:", h_host),
                        ("kind:url", h_kind),
                        ("len:>100", h_len),
                        ("uses:>2", h_uses),
                        ("dir:", h_dir),
                    ]
                };
                div()
                    .id("search-filter-help-bar")
                    .flex_shrink_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.muted))
                            .child(t.search_filters_label()),
                    )
                    .children(chips.iter().enumerate().map(|(ci, &(token, hint))| {
                        let tok_owned = token.to_string();
                        div()
                            .id(("search-filter-chip", ci))
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(palette.background))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .hover(move |s| s.bg(hover_btn_bg))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_search_query_text(this.app.query_with_filter(&tok_owned), window, cx);
                            }))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.accent))
                                    .child(token),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.muted))
                                    .opacity(0.75)
                                    .child(hint),
                            )
                    }))
                    .into_any_element()
            });

            let folder_bar = self.folder_bar(cx);
            let shell_dir_bar: Option<AnyElement> =
                (self.app.category == CategoryTab::Shell).then(|| {
                    let top_dirs = self.app.top_shell_dirs(6);
                    if top_dirs.is_empty() {
                        return None;
                    }
                    let active_dir_token = self
                        .app.query
                        .split_whitespace()
                        .find_map(|tok| tok.strip_prefix("dir:").or_else(|| tok.strip_prefix("cwd:")))
                        .map(|s| s.to_ascii_lowercase());
                    Some(
                        div()
                            .id("shell-dir-filter-bar")
                            .flex_shrink_0()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .child(icons::icon_glyph(icons::FOLDER, rgb(0xE0AF68)))
                            .child(
                                div()
                                    .id("shell-dir-chip-all")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if active_dir_token.is_none() {
                                        rgb(palette.accent)
                                    } else {
                                        rgb(palette.background)
                                    })
                                    .when(active_dir_token.is_some(), |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                    .text_color(if active_dir_token.is_none() {
                                        rgb(palette.background)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_search_query_text(this.app.query_in_dir(None), window, cx);
                                    }))
                                    .child(t.all_dirs_label()),
                            )
                            .children(top_dirs.into_iter().enumerate().map(|(di, (dir, cnt))| {
                                let is_active = active_dir_token
                                    .as_deref()
                                    .is_some_and(|tok| dir.to_ascii_lowercase().contains(tok));
                                let dir_click = dir.clone();
                                div()
                                    .id(("shell-dir-chip", di))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if is_active {
                                        rgb(palette.accent)
                                    } else {
                                        rgb(palette.background)
                                    })
                                    .when(!is_active, |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                    .text_color(if is_active {
                                        rgb(palette.background)
                                    } else {
                                        rgb(palette.foreground)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if is_active {
                                            this.set_search_query_text(this.app.query_in_dir(None), window, cx);
                                        } else {
                                            this.set_search_query_text(this.app.query_in_dir(Some(&dir_click)), window, cx);
                                        }
                                    }))
                                    .child(format!("{dir} ({cnt})"))
                            }))
                            .into_any_element(),
                    )
                })
                .flatten();

            let active_filters = self.app.active_search_filter_tokens();
            let active_filter_bar: Option<AnyElement> = (!active_filters.is_empty()).then(|| {
                div()
                    .id("active-filter-chips-bar")
                    .flex_shrink_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_0p5()
                    .children(active_filters.into_iter().enumerate().map(|(fi, tok)| {
                        let tok_remove = tok.clone();
                        div()
                            .id(("active-filter-pill", fi))
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(self.selection_alpha())
                            .border_1()
                            .border_color(rgb(palette.accent))
                            .hover(move |s| s.bg(hover_btn_bg))
                            .text_xs()
                            .text_color(rgb(palette.selection_fg))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_search_query_text(this.app.query_without_filter(&tok_remove), window, cx);
                            }))
                            .child(tok)
                            .child(icons::icon_glyph(icons::CLOSE, rgb(palette.accent)))
                    }))
                    .into_any_element()
            });

            let prompt_role_bar: Option<AnyElement> =
                (self.app.category == CategoryTab::Prompts).then(|| {
                    let roles = [
                        (PromptRoleFilter::All, t.pick("All", "すべて", "全部", "전체")),
                        (PromptRoleFilter::Prompts, t.pick("Prompts", "プロンプト", "提示词", "프롬프트")),
                        (PromptRoleFilter::Responses, t.pick("Responses", "応答", "回复", "응답")),
                    ];
                    div()
                        .id("prompt-role-filter-bar")
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(self.surface_alpha())
                        .border_1()
                        .border_color(rgb(palette.border))
                        .child(icons::icon_glyph(icons::SPARKLE, rgb(0xA78BFA)))
                        .children(roles.into_iter().enumerate().map(|(ri, (role, label))| {
                            let active = self.app.prompt_role_filter == role;
                            div()
                                .id(("prompt-role-chip", ri))
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(if active {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.background)
                                })
                                .when(!active, |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                .text_color(if active {
                                    rgb(palette.background)
                                } else {
                                    rgb(palette.foreground)
                                })
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.app.show_prompt_role(role);
                                    this.settle(cx);
                                }))
                                .child(label)
                        }))
                        .into_any_element()
                });

            if is_reversed {
                body_sections.push(main_panes);
                body_sections.extend(key_bar);
                if let Some(bar) = prompt_role_bar {
                    body_sections.push(bar);
                }
                if let Some(bar) = shell_dir_bar {
                    body_sections.push(bar);
                }
                body_sections.extend(folder_bar);
                body_sections.extend(category_tabs);
                if let Some(bar) = active_filter_bar {
                    body_sections.push(bar);
                }
                if let Some(bar) = search_help_bar {
                    body_sections.push(bar);
                }
                if let Some(banner) = approval_banner {
                    body_sections.push(banner);
                }
                body_sections.push(search_bar);
            } else {
                body_sections.push(search_bar);
                if let Some(bar) = active_filter_bar {
                    body_sections.push(bar);
                }
                if let Some(bar) = search_help_bar {
                    body_sections.push(bar);
                }
                if let Some(banner) = approval_banner {
                    body_sections.push(banner);
                }
                body_sections.extend(category_tabs);
                if let Some(bar) = prompt_role_bar {
                    body_sections.push(bar);
                }
                if let Some(bar) = shell_dir_bar {
                    body_sections.push(bar);
                }
                body_sections.extend(folder_bar);
                body_sections.push(main_panes);
                body_sections.extend(key_bar);
            }
        }

        let root = div()
            .key_context("KopipePopup")
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.app.pending_paste = None))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::quit_on_input_escape))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_page(10, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_page(-10, cx)))
            .on_action(cx.listener(Self::extend_select_next))
            .on_action(cx.listener(Self::extend_select_prev))
            .on_action(cx.listener(Self::select_row))
            .on_action(cx.listener(Self::toggle_detail))
            .on_action(cx.listener(|this, _: &PrevFolder, w, cx| this.step_folder(-1, w, cx)))
            .on_action(cx.listener(|this, _: &NextFolder, w, cx| this.step_folder(1, w, cx)))
            .on_action(cx.listener(Self::move_to_folder))
            .on_action(cx.listener(Self::next_category))
            .on_action(cx.listener(Self::prev_category))
            .on_action(cx.listener(Self::cycle_scope))
            .on_action(cx.listener(Self::toggle_pin))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::undo_last_delete))
            .on_action(cx.listener(Self::edit_selected))
            .on_action(cx.listener(|this, action: &emacs::EmacsKill, window, cx| {
                if let Some((field, secret)) = this.focused_editor_field(window, cx) {
                    emacs::kill(field, *action, secret, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &emacs::EmacsYank, window, cx| {
                if let Some((field, _)) = this.focused_editor_field(window, cx) {
                    emacs::yank(field, window, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &emacs::EmacsNoop, _, _| {}))
            .on_action(cx.listener(|this, _: &InsertFromHistory, window, cx| this.open_insert(window, cx)))
            .on_action(cx.listener(Self::new_snippet_action))
            .on_action(cx.listener(|this, _: &SelectQuery, window, cx| {
                // InputEvent::Change may still be queued after fast typing.
                if this.search_input.read(cx).value().is_empty() {
                    this.new_snippet_action(&NewSnippet, window, cx);
                } else {
                    this.search_input.update(cx, |input, cx| input.select_all(window, cx));
                }
            }))
            .on_action(cx.listener(Self::pick_color_action))
            .on_action(cx.listener(Self::toggle_settings))
            .on_action(cx.listener(Self::toggle_compact_mode))
            .on_action(cx.listener(Self::toggle_expand_preview))
            .on_action(cx.listener(|this, _: &OpenReaderView, window, cx| this.view_selected(window, cx)))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_command_palette(window, cx);
            }))
            .on_action(cx.listener(Self::open_selected_url))
            .on_action(cx.listener(Self::preview_link))
            .on_action(cx.listener(Self::paste_selected))
            .on_action(cx.listener(Self::copy_only_selected))
            .on_action(cx.listener(Self::confirm_edit_paste))
            .on_action(cx.listener(|this, _: &SaveOnly, window, cx| this.save_inline_text_edit(false, window, cx)))
            .on_action(cx.listener(|this, _: &QuickPaste1, window, cx| {
                this.quick_paste(0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste2, window, cx| {
                this.quick_paste(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste3, window, cx| {
                this.quick_paste(2, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste4, window, cx| {
                this.quick_paste(3, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste5, window, cx| {
                this.quick_paste(4, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste6, window, cx| {
                this.quick_paste(5, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste7, window, cx| {
                this.quick_paste(6, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste8, window, cx| {
                this.quick_paste(7, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickPaste9, window, cx| {
                this.quick_paste(8, window, cx);
            }))
            .on_action(cx.listener(Self::jump_to_tab))
            .on_action(cx.listener(|this, _: &SaveToFile, _, cx| {
                this.save_current_to_file(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenExternalEditor, window, cx| {
                this.open_in_external_editor(window, cx);
            }))
            .on_action(cx.listener(Self::one_hand_cycle))
            .on_action(cx.listener(Self::grab_screen_text_action))
            .on_action(cx.listener(Self::create_bundle_action))
            .on_action(cx.listener(Self::open_bundles))
            .on_action(cx.listener(Self::promote_prompt_action))
            .on_action(cx.listener(|this, _: &ImageToolCrop, window, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    if st.text_input_focused(window, cx) {
                        cx.propagate();
                        return;
                    }
                    st.tool = ImageEditTool::Crop;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolHighlight, window, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    if st.text_input_focused(window, cx) {
                        cx.propagate();
                        return;
                    }
                    st.tool = ImageEditTool::Highlight;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolMosaic, window, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    if st.text_input_focused(window, cx) {
                        cx.propagate();
                        return;
                    }
                    st.tool = ImageEditTool::Mosaic;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolArrow, window, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    if st.text_input_focused(window, cx) {
                        cx.propagate();
                        return;
                    }
                    st.tool = ImageEditTool::Arrow;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolText, window, cx| {
                let placeholder = this.l10n().pick(
                    "Type label, then click image to place",
                    "注釈を入力して画像をクリック",
                    "输入标注后点击图片放置",
                    "주석을 입력하고 이미지를 클릭하세요",
                );
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    if st.text_input_focused(window, cx) {
                        cx.propagate();
                        return;
                    }
                    st.tool = ImageEditTool::Text;
                    let input = st.ensure_text_input(window, cx, placeholder);
                    window.focus(&input.focus_handle(cx), cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageUndo, _, cx| {
                let err = if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.undo();
                    st.take_error()
                } else {
                    None
                };
                if let Some(msg) = err {
                    this.show_toast(msg, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ImageRedo, _, cx| {
                let err = if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.redo();
                    st.take_error()
                } else {
                    None
                };
                if let Some(msg) = err {
                    this.show_toast(msg, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ImageTextReady, window, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &this.right_mode
                    && st.text_input_focused(window, cx)
                {
                    window.focus(&this.image_focus, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SettingsStepPrev, window, cx| {
                if this.settings_open && this.settings_query.trim().is_empty() {
                    this.settings_step_focused_item(-1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SettingsStepNext, window, cx| {
                if this.settings_open && this.settings_query.trim().is_empty() {
                    this.settings_step_focused_item(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SettingsActivate, window, cx| {
                if this.settings_open && this.settings_query.trim().is_empty() {
                    this.settings_activate_focused_item(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SettingsFocusSearch, window, cx| {
                if this.settings_open {
                    this.settings_focus_search(window, cx);
                }
            }))
            .v_flex()
            .size_full()
            .font(Font {
                family: self.ui_font.clone(),
                fallbacks: Some(self.ui_font_fallbacks()),
                ..Font::default()
            })
            .rounded_xl()
            .overflow_hidden()
            .bg(self.bg_alpha())
            .text_color(rgb(palette.foreground))
            .p_3()
            .gap_2p5()
            .when(compact_preview, |el| el.p_2().gap_1p5())
            .children(body_sections)
            .when_some(self.render_reader_overlay(window, cx), |el, overlay| {
                el.child(overlay)
            })
            // Floating toast notification (positioned clear of top/bottom action bars)
            .when_some(self.toast.clone(), |el, msg| {
                let toast_top = is_reversed && !self.settings_open;
                let undo = self.undo.is_some();
                el.child(
                    div()
                        .absolute()
                        .when(toast_top, |el| el.top(px(54.0)))
                        // The selection bar takes up to three lines in the simple window.
                        .when(!toast_top, |el| el.bottom(if selecting { rems(6.75).into() } else { Length::from(px(56.)) }))
                        .right_3()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .shadow_md()
                        .bg(rgb(palette.accent))
                        .text_color(rgb(palette.background))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(msg)
                        .when(undo, |el| {
                            el.child(
                                div()
                                    .id("toast-undo-delete-btn")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.background))
                                    .hover(move |s| s.bg(hover_btn_bg))
                                    .text_color(rgb(palette.accent))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.undo_last_delete(&UndoDelete, window, cx);
                                    }))
                                    .child(self.l10n().pick(
                                        "Undo (Ctrl+Z)", "元に戻す (Ctrl+Z)",
                                        "撤销 (Ctrl+Z)", "실행 취소 (Ctrl+Z)",
                                    )),
                            )
                        }),
                )
            })
            .when_some(self.image_lightbox.clone(), |el, path| {
                el.child(
                    div()
                        .id("image-lightbox-backdrop")
                        .occlude()
                        .absolute()
                        .inset_0()
                        .p_4()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x000000D4))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.image_lightbox = None;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .relative()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(path)
                                        .max_w_full()
                                        .max_h_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .child(
                                    div()
                                        .id("image-lightbox-close")
                                        .absolute()
                                        .top_2()
                                        .right_2()
                                        .h_flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.surface))
                                        .border_1()
                                        .border_color(rgb(palette.border))
                                        .hover(move |s| s.bg(hover_btn_bg))
                                        .text_xs()
                                        .text_color(rgb(palette.foreground))
                                        .child(icons::icon_glyph(
                                            icons::CLOSE,
                                            rgb(palette.foreground),
                                        ))
                                        .child("Esc"),
                                ),
                        ),
                )
            })
            .when_some(self.render_command_palette_overlay(cx), |el, overlay| {
                el.child(overlay)
            });
        let shell = div()
            .relative()
            .size_full()
            .font(Font {
                family: self.ui_font.clone(),
                fallbacks: Some(self.ui_font_fallbacks()),
                ..Font::default()
            })
            .child(root)
            .when_some(self.pending_discard.as_ref(), |el, prompt| {
                el.child(self.render_discard(prompt, cx))
            })
            .when_some(self.pending_purge.as_ref(), |el, prompt| {
                el.child(self.render_purge(prompt, cx))
            });
        self.with_keybind_help(shell, help, window, cx)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DateBucket {
    Today,
    Yesterday,
    ThisWeek,
    Earlier,
}

/// Both times are local, so that yesterday starts at midnight.
fn date_bucket(now_ms: i64, ts_ms: i64) -> DateBucket {
    const DAY_MS: i64 = 86_400_000;
    match now_ms.div_euclid(DAY_MS) - ts_ms.div_euclid(DAY_MS) {
        ..=0 => DateBucket::Today,
        1 => DateBucket::Yesterday,
        2..=6 => DateBucket::ThisWeek,
        _ => DateBucket::Earlier,
    }
}

fn date_bucket_label(bucket: DateBucket, t: i18n::L10n) -> &'static str {
    match bucket {
        DateBucket::Today => t.date_today(),
        DateBucket::Yesterday => t.date_yesterday(),
        DateBucket::ThisWeek => t.date_this_week(),
        DateBucket::Earlier => t.date_earlier(),
    }
}

fn render_date_separator(label: &'static str, first: bool, palette: &ThemePalette) -> AnyElement {
    div()
        .h_flex()
        .items_center()
        .gap_2()
        .px_2()
        .when(first, |el| el.pt_1())
        .when(!first, |el| el.pt_2p5())
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.muted))
                .opacity(0.85)
                .child(label),
        )
        .child(div().flex_1().h(px(1.0)).bg(hex_alpha(palette.border, 0.7)))
        .into_any_element()
}

fn render_empty_state(
    icon: &'static str,
    message: &'static str,
    loading: bool,
    palette: &ThemePalette,
) -> AnyElement {
    div()
        .flex_1()
        .v_flex()
        .items_center()
        .justify_center()
        .gap_2()
        .p_4()
        .child(
            div()
                .text_2xl()
                .text_color(if loading {
                    rgb(palette.accent)
                } else {
                    rgb(palette.muted)
                })
                .opacity(0.8)
                .child(icon),
        )
        .child(
            div()
                .text_sm()
                .text_color(rgb(palette.muted))
                .child(message),
        )
        .into_any_element()
}

fn make_tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
}

fn action_button(label: &str, primary: bool, palette: &ThemePalette, id: &'static str) -> Stateful<Div> {
    action_button_with_icon("", label, primary, palette, id)
}

fn action_button_with_icon(
    icon: &'static str,
    label: &str,
    primary: bool,
    palette: &ThemePalette,
    id: &'static str,
) -> Stateful<Div> {
    let tone = if primary { chrome::ButtonTone::Primary } else { chrome::ButtonTone::Secondary };
    chrome::button(id, icon, label, None, tone, palette)
}

/// Adds the number of rows to a message when it covers more than one.
fn done_of(message: &str, done: usize, total: usize) -> String {
    match total {
        1 => message.to_owned(),
        _ if done == total => format!("{message} ({total})"),
        _ => format!("{message} ({done} / {total})"),
    }
}

fn bind_kopipe_keys(cx: &mut App) {
    bundles::bind_keys(cx);
    insert_history::bind_keys(cx);
    tabs::bind_keys(cx);
    // Dictation tools can send a terminal paste shortcut to a focused text field.
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-v", gpui_kit::component::input::Paste, Some("Input")),
        KeyBinding::new("shift-insert", gpui_kit::component::input::Paste, Some("Input")),
    ]);
    cx.bind_keys([
        KeyBinding::new("ctrl-alt-s", SaveOnly, Some("KopipeEditor > Input")),
        KeyBinding::new("escape", Quit, Some("KopipePasteOnce")),
        KeyBinding::new("ctrl-enter", ConfirmDiscard, Some("KopipePasteOnce")),
        KeyBinding::new("escape", Quit, Some("KopipeDiscard")),
        KeyBinding::new("ctrl-shift-d", ConfirmDiscard, Some("KopipeDiscard")),
        KeyBinding::new("escape", Quit, Some("KopipePurge")),
        KeyBinding::new("ctrl-shift-d", ConfirmPurge, Some("KopipePurge")),
        KeyBinding::new("escape", Quit, Some("KopipePopup")),
        KeyBinding::new("ctrl-n", SelectNext, Some("KopipePopup")),
        KeyBinding::new("down", SelectNext, Some("KopipePopup")),
        KeyBinding::new("shift-down", ExtendSelectNext, Some("KopipePopup")),
        KeyBinding::new("ctrl-p", SelectPrev, Some("KopipePopup")),
        KeyBinding::new("up", SelectPrev, Some("KopipePopup")),
        KeyBinding::new("shift-up", ExtendSelectPrev, Some("KopipePopup")),
        KeyBinding::new("pagedown", PageDown, Some("KopipePopup")),
        KeyBinding::new("pagedown", PageDown, Some("KopipeSearchInput > Input")),
        KeyBinding::new("pageup", PageUp, Some("KopipePopup")),
        KeyBinding::new("pageup", PageUp, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-x", SelectRow, Some("KopipePopup")),
        KeyBinding::new("ctrl-x", SelectRow, Some("KopipeSearchInput > Input")),
        KeyBinding::new("alt-enter", SelectRow, Some("KopipeSearchInput > Input")),
        KeyBinding::new("space", ToggleDetail, Some("KopipePopup")),
        KeyBinding::new("space", ToggleDetail, Some("KopipeSearchInput > Input")),
        KeyBinding::new("left", PrevFolder, Some("KopipeSearchInput > Input")),
        KeyBinding::new("right", NextFolder, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-m", MoveToFolder, Some("KopipePopup")),
        KeyBinding::new("ctrl-m", MoveToFolder, Some("KopipeSearchInput > Input")),
        KeyBinding::new("tab", NextCategory, Some("KopipePopup")),
        KeyBinding::new("shift-tab", PrevCategory, Some("KopipePopup")),
        KeyBinding::new("ctrl-f", CycleScope, Some("KopipePopup")),
        KeyBinding::new("ctrl-f", CycleScope, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-s", TogglePin, Some("KopipePopup")),
        KeyBinding::new("ctrl-d", DeleteSelected, Some("KopipePopup")),
        KeyBinding::new("ctrl-d", DeleteSelected, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-z", UndoDelete, Some("KopipePopup")),
        KeyBinding::new("ctrl-z", UndoDelete, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-e", EditSelected, Some("KopipePopup")),
        KeyBinding::new("ctrl-e", EditSelected, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-a", NewSnippet, Some("KopipePopup")),
        KeyBinding::new("ctrl-a", SelectQuery, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-shift-a", NewSnippet, Some("KopipePopup")),
        KeyBinding::new("ctrl-shift-a", NewSnippet, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-k", PickColor, Some("KopipePopup")),
        KeyBinding::new("ctrl-k", PickColor, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("KopipePopup")),
        KeyBinding::new("ctrl-/", ToggleCompactMode, Some("KopipePopup")),
        KeyBinding::new("ctrl-l", ToggleExpandPreview, Some("KopipePopup")),
        KeyBinding::new("ctrl-r", OpenReaderView, Some("KopipePopup")),
        KeyBinding::new("ctrl-r", OpenReaderView, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-shift-p", OpenCommandPalette, Some("KopipePopup")),
        KeyBinding::new(
            "ctrl-shift-p",
            OpenCommandPalette,
            Some("KopipeSearchInput > Input"),
        ),
        KeyBinding::new(
            "ctrl-shift-p",
            OpenCommandPalette,
            Some("KopipeReaderView"),
        ),
        KeyBinding::new(
            "ctrl-shift-p",
            OpenCommandPalette,
            Some("KopipePaletteInput > Input"),
        ),
        KeyBinding::new("ctrl-space", OpenCommandPalette, Some("KopipePopup")),
        KeyBinding::new(
            "ctrl-space",
            OpenCommandPalette,
            Some("KopipeSearchInput > Input"),
        ),
        KeyBinding::new("ctrl-space", OpenCommandPalette, Some("KopipeReaderView")),
        KeyBinding::new(
            "ctrl-space",
            OpenCommandPalette,
            Some("KopipePaletteInput > Input"),
        ),
        KeyBinding::new("down", SelectNext, Some("KopipePaletteInput > Input")),
        KeyBinding::new("ctrl-n", SelectNext, Some("KopipePaletteInput > Input")),
        KeyBinding::new("up", SelectPrev, Some("KopipePaletteInput > Input")),
        KeyBinding::new("ctrl-p", SelectPrev, Some("KopipePaletteInput > Input")),
        KeyBinding::new("pagedown", PageDown, Some("KopipePaletteInput > Input")),
        KeyBinding::new("pageup", PageUp, Some("KopipePaletteInput > Input")),
        KeyBinding::new("ctrl-o", OpenSelectedUrl, Some("KopipePopup")),
        KeyBinding::new("ctrl-i", PreviewLink, Some("KopipePopup")),
        KeyBinding::new("ctrl-enter", ConfirmEditPaste, Some("KopipePopup")),
        KeyBinding::new("enter", ConfirmEditPaste, Some("KopipeChoice")),
        KeyBinding::new("left", SelectPrev, Some("KopipeChoice")),
        KeyBinding::new("right", SelectNext, Some("KopipeChoice")),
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
        KeyBinding::new("ctrl-shift-s", SaveToFile, Some("KopipePopup")),
        KeyBinding::new("ctrl-shift-e", OpenExternalEditor, Some("KopipePopup")),
        // Every input: on macOS they bind this key to selecting up to the end of the line.
        KeyBinding::new("ctrl-shift-e", OpenExternalEditor, Some("KopipePopup > Input")),
        KeyBinding::new("alt-v", OneHandCycle, Some("KopipePopup")),
        KeyBinding::new("alt-v", OneHandCycle, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-shift-o", GrabScreenText, Some("KopipePopup")),
        KeyBinding::new("ctrl-shift-o", GrabScreenText, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-b", CreateBundle, Some("KopipePopup")),
        KeyBinding::new("ctrl-b", CreateBundle, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-shift-b", OpenBundles, Some("KopipePopup")),
        KeyBinding::new("ctrl-shift-b", OpenBundles, Some("KopipeSearchInput > Input")),
        KeyBinding::new("ctrl-t", PromotePrompt, Some("KopipePopup")),
        KeyBinding::new("ctrl-t", PromotePrompt, Some("KopipeSearchInput > Input")),
        KeyBinding::new("1", ImageToolCrop, Some("KopipeImageEdit")),
        KeyBinding::new("2", ImageToolHighlight, Some("KopipeImageEdit")),
        KeyBinding::new("3", ImageToolMosaic, Some("KopipeImageEdit")),
        KeyBinding::new("4", ImageToolArrow, Some("KopipeImageEdit")),
        KeyBinding::new("5", ImageToolText, Some("KopipeImageEdit")),
        KeyBinding::new("ctrl-z", ImageUndo, Some("KopipeImageEdit")),
        KeyBinding::new("ctrl-shift-z", ImageRedo, Some("KopipeImageEdit")),
        KeyBinding::new("ctrl-y", ImageRedo, Some("KopipeImageEdit")),
        KeyBinding::new("enter", ImageTextReady, Some("KopipeImageText > Input")),
        KeyBinding::new("left", SettingsStepPrev, Some("KopipeSettings")),
        KeyBinding::new("right", SettingsStepNext, Some("KopipeSettings")),
        KeyBinding::new("space", SettingsActivate, Some("KopipeSettings")),
        KeyBinding::new("/", SettingsFocusSearch, Some("KopipeSettings")),
        KeyBinding::new("ctrl-f", SettingsFocusSearch, Some("KopipeSettings")),
        KeyBinding::new("down", SelectNext, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("ctrl-n", SelectNext, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("up", SelectPrev, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("ctrl-p", SelectPrev, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("enter", PasteSelected, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("escape", Quit, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("tab", NextCategory, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("shift-tab", PrevCategory, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("ctrl-s", TogglePin, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("KopipeSettingsSearch > Input")),
    ]);
    emacs::bind_keys(cx);
}

fn apply_font_size_to_window(font_size: f32, window: &mut Window, cx: &mut App) {
    let clamped = font_size.clamp(UiConfig::MIN_FONT_SIZE, UiConfig::MAX_FONT_SIZE);
    window.set_rem_size(px(clamped));
    let theme = Theme::global_mut(cx);
    theme.font_size = px(clamped);
    theme.mono_font_size = px((clamped * 0.8125).clamp(10.0, 20.0));
}

fn fit_popup_size_to_display(
    requested_w: f32,
    requested_h: f32,
    display_size: Option<gpui_kit::Size<Pixels>>,
) -> (f32, f32) {
    let Some(disp) = display_size else {
        return (requested_w, requested_h);
    };
    let max_w = (f32::from(disp.width) - 64.0).max(1.0);
    let max_h = (f32::from(disp.height) - 80.0).max(1.0);
    (requested_w.min(max_w), requested_h.min(max_h))
}

#[cfg(target_os = "linux")]
fn linux_popup_kind(placement: Option<kopipe_core::PopupPlacement>, floats: bool) -> WindowKind {
    // Superwhisper targets the active xdg_toplevel and refuses to paste while
    // an exclusive layer holds the keyboard on behalf of another window.
    if floats {
        return WindowKind::PopUp;
    }

    let (anchor, margin, exclusive_zone) = if let Some(pos) = placement {
        // GPUI Component draws a 20px client shadow inside the Wayland surface.
        const INSET: f32 = 20.;
        (
            Anchor::TOP | Anchor::LEFT,
            Some((px(pos.top - INSET), px(0.), px(0.), px(pos.left - INSET))),
            Some(px(-1.0)),
        )
    } else {
        (Anchor::empty(), None, None)
    };
    WindowKind::LayerShell(LayerShellOptions {
        namespace: "kopipe".to_string(),
        layer: Layer::Overlay,
        anchor,
        exclusive_zone,
        exclusive_edge: None,
        margin,
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
    })
}

fn open_kopipe_window(
    palette: ThemePalette,
    target_window: Option<WindowContext>,
    initial_tab: CategoryTab,
    details: bool,
    resident: bool,
    approval: Option<(SecretApprovalPrompt, std::time::Instant)>,
    cx: &mut App,
) -> Task<Option<popup::ResidentPopup>> {
    let cfg = KopipeConfig::load_or_default();
    // Wayland may expose outputs without designating a primary display.
    let display_size = cx.primary_display().map(|d| d.visible_bounds().size).or_else(|| {
        cx.displays().iter().map(|d| d.visible_bounds().size).reduce(|a, b| a.min(&b))
    });
    let full = (cfg.ui.clamped_width(), cfg.ui.clamped_height());
    let first = if initial_tab == CategoryTab::All && !details {
        simple_view::window_size(cfg.ui.clamped_font_size(), full)
    } else {
        full
    };
    // Only Hyprland can move an open popup. Elsewhere the caret needs room for the full
    // size from the start.
    let (near_w, near_h) = if cfg!(target_os = "linux") { first } else { full };
    let placement = kopipe_platform::resolve_popup_position(&cfg.ui.position, near_w, near_h);

    #[cfg(target_os = "linux")]
    let (placement, kind) = {
        let floats = placement.is_some_and(kopipe_platform::prepare_hyprland_popup);
        let placement = if floats { placement } else { placement.map(|p| p.resized(full.0, full.1)) };
        (placement, linux_popup_kind(placement, floats))
    };
    #[cfg(not(target_os = "linux"))]
    let kind = WindowKind::PopUp;

    let layout_direction = placement
        .map(|p| p.layout_direction())
        .unwrap_or(PopupLayoutDirection::TopToBottom);
    let room = placement
        .map(|p| (p.width, p.height))
        .unwrap_or_else(|| fit_popup_size_to_display(full.0, full.1, display_size));
    let (win_w, win_h) = (first.0.min(room.0), first.1.min(room.1));
    let mut initial_bounds = Bounds::centered(None, size(px(win_w), px(win_h)), cx);
    if let Some(pos) = placement.filter(|_| cfg!(target_os = "windows")) {
        initial_bounds.origin = Point::new(px(pos.left), px(pos.top));
    } else if let Some(display) = cx.primary_display().map(|d| d.visible_bounds()) {
        let x = simple_view::centered_start(f32::from(display.size.width), win_w, room.0);
        let y = simple_view::centered_start(f32::from(display.size.height), win_h, room.1);
        initial_bounds.origin.x = display.left() + px(x);
        // macOS resizes a window from its bottom left corner, other systems from the top left.
        initial_bounds.origin.y =
            if cfg!(target_os = "macos") { display.bottom() - px(y + win_h) } else { display.top() + px(y) };
    }

    let overlay_options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(initial_bounds)),
        #[cfg(target_os = "windows")]
        display_id: placement.and_then(|p| {
            cx.displays().into_iter().find(|d| {
                let origin = d.visible_bounds().origin;
                origin.x == px(p.work_area.left) && origin.y == px(p.work_area.top)
            }).map(|d| d.id())
        }),
        titlebar: None,
        // Keep the transparent Wayland surface from creation through first paint.
        #[cfg(target_os = "linux")]
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Blurred,
        focus: true,
        show: true,
        kind,
        app_id: Some("kopipe".to_string()),
        ..Default::default()
    };

    let fallback_palette = palette.clone();
    let fallback_target = target_window.clone();
    let open_task = gpui_kit::open_window(overlay_options, cx, move |window, cx| {
        #[cfg(target_os = "linux")]
        window.set_window_title("Kopipe");
        cx.new(|cx| {
            let mut popup = KopipeWindow::new(
                palette.clone(),
                target_window.clone(),
                initial_tab,
                layout_direction,
                resident,
                window,
                cx,
            );
            popup.simple &= !details;
            popup.placement = placement;
            popup.fitted_size = first;
            popup.opening_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(150));
            popup
        })
    });

    cx.spawn(async move |cx| {
        let (handle, view) = match open_task.await {
            Ok(opened) => opened,
            Err(_) => {
                let fallback_task = cx.update(|cx| {
                    let fallback_options = WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                            None,
                            size(px(win_w), px(win_h)),
                            cx,
                        ))),
                        titlebar: None,
                        window_background: WindowBackgroundAppearance::Blurred,
                        focus: true,
                        show: true,
                        kind: WindowKind::PopUp,
                        app_id: Some("kopipe".to_string()),
                        ..Default::default()
                    };
                    gpui_kit::open_window(fallback_options, cx, move |window, cx| {
                        cx.new(|cx| {
                            let mut popup = KopipeWindow::new(
                                fallback_palette.clone(),
                                fallback_target.clone(),
                                initial_tab,
                                PopupLayoutDirection::TopToBottom,
                                resident,
                                window,
                                cx,
                            );
                            popup.simple &= !details;
                            popup
                        })
                    })
                });
                fallback_task.await.ok()?
            }
        };
        let popup = popup::ResidentPopup::new(handle, &view);
        handle.update(cx, |_, window, cx| {
            gpui_kit::base::Root::update(window, cx, |root, _, cx| {
                root.style().background = Some(gpui_kit::transparent_black().into());
                cx.notify();
            });
            let weak = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                weak.update(cx, |this, cx| this.allow_popup_close(window, cx))
                    .unwrap_or(true)
            });
            if let Some((prompt, received)) = approval {
                view.update(cx, |this, cx| this.request_secret_approval(prompt, received, window, cx));
            }
        }).ok()?;
        Some(popup)
    })
}

pub fn run_ui(target_window: Option<WindowContext>, initial_tab: CategoryTab) -> anyhow::Result<()> {
    run_popup(Some(initial_tab), false, target_window, false)
}

struct SocketCleanupGuard(PathBuf);

impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run a persistent, pre-warmed GPUI process that stays resident in the background
/// with `QuitMode::Explicit`, keeping the Wayland connection, wgpu/Vulkan device,
/// font cache, and Romaji dictionary warm so `kopipe toggle` opens in milliseconds.
pub fn run_ui_server(
    initial_open: Option<CategoryTab>,
    details: bool,
    initial_target: Option<WindowContext>,
) -> anyhow::Result<()> {
    run_popup(initial_open, details, initial_target, true)
}

fn run_popup(
    initial_open: Option<CategoryTab>,
    details: bool,
    initial_target: Option<WindowContext>,
    resident: bool,
) -> anyhow::Result<()> {
    let sock_path = if resident { default_ui_socket_path() } else { one_shot_socket_path() };
    let listener = bind_ui_listener(&sock_path)?;
    let mut cleanup = Some(SocketCleanupGuard(sock_path));
    if resident {
        thread::spawn(kopipe_core::warm_romaji_dictionary);
    }

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        loop {
            let Ok(stream) = listener.accept() else {
                continue;
            };
            let tx = tx.clone();
            let _ = handle_ui_connection(stream, move |cmd| match cmd {
                UiCommand::Ping => UiResponse::Pong,
                other if !resident && other != UiCommand::Close => UiResponse::Error {
                    message: "one-shot popup accepts close requests only".into(),
                },
                other => {
                    if tx.send((other, std::time::Instant::now())).is_ok() {
                        UiResponse::Ok
                    } else {
                        UiResponse::Error {
                            message: "UI event loop closed".to_string(),
                        }
                    }
                }
            });
        }
    });

    gpui_kit::application()
        .with_quit_mode(if resident { QuitMode::Explicit } else { QuitMode::LastWindowClosed })
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            configure_system_fonts(cx);
            bind_kopipe_keys(cx);

            // A one-shot process can stay alive while its external editor is
            // open. Stop routing toggles to it as soon as the popup is gone.
            cx.on_window_closed(move |_, _| {
                if !resident {
                    cleanup.take();
                }
            }).detach();
            let initial = initial_open.map(|tab| {
                let palette = kopipe_platform::load_platform_theme();
                open_kopipe_window(palette, initial_target, tab, details, resident, None, cx)
            });
            cx.spawn(async move |cx| {
                let mut active = match initial {
                    Some(opening) => opening.await,
                    None => None,
                };
                let mut rx = rx;
                loop {
                    let (cmd_opt, returned_rx) = cx
                        .background_executor()
                        .spawn(async move {
                            let cmd = rx.recv().ok();
                            (cmd, rx)
                        })
                        .await;
                    rx = returned_rx;
                    let Some((cmd, received)) = cmd_opt else {
                        break;
                    };
                    let opening = cx.update(|cx| popup::dispatch(&mut active, cmd, received, cx));
                    if let Some(opening) = opening {
                        active = opening.await;
                    }
                }
            })
            .detach();
        });

    Ok(())
}

pub const EMBEDDED_FONT_FAMILY: &str = "OpenMono Nerd";
pub const EMBEDDED_CJK_FONT_FAMILY: &str = "Noto Sans Mono CJK JP";

const EMBEDDED_FONT_BOLD: &[u8] = include_bytes!("../assets/fonts/OpenMonoNerd-Bold.ttf");
const EMBEDDED_FONT_CJK: &[u8] = include_bytes!("../assets/fonts/NotoSansMonoCJKjp-VF.otf");

pub(crate) const EMBEDDED_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/OpenMonoNerd-Regular.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-Medium.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-SemiBold.ttf"),
    EMBEDDED_FONT_BOLD,
    EMBEDDED_FONT_CJK,
];

pub(crate) const ANNOTATION_FONTS: &[&[u8]] = &[EMBEDDED_FONT_BOLD, EMBEDDED_FONT_CJK];

fn popup_palette(preset: &str, platform: ThemePalette, cx: &mut App) -> ThemePalette {
    let palette = ThemePalette::resolve_with_preset(preset, platform);
    let colors = &mut Theme::global_mut(cx).colors;
    colors.background = rgb(palette.surface).into();
    colors.foreground = rgb(palette.foreground).into();
    colors.muted_foreground = rgb(palette.muted).into();
    colors.input = rgb(palette.border).into();
    colors.border = rgb(palette.border).into();
    colors.ring = rgb(palette.accent).into();
    colors.caret = rgb(palette.accent).into();
    colors.selection = hex_alpha(palette.accent, 0.32).into();
    colors.popover = rgb(palette.surface).into();
    colors.popover_foreground = rgb(palette.foreground).into();
    palette
}

pub(crate) fn configure_system_fonts(cx: &mut App) {
    // Remove gpui-component's default light-colored 1px client-side window border.
    Theme::global_mut(cx).colors.window_border = gpui_kit::transparent_black();

    let embedded_fonts = EMBEDDED_FONTS
        .iter()
        .map(|bytes| std::borrow::Cow::Borrowed(*bytes))
        .collect();
    let _ = cx.text_system().add_fonts(embedded_fonts);

    let theme = Theme::global_mut(cx);
    theme.font_family = EMBEDDED_FONT_FAMILY.into();
    theme.mono_font_family = EMBEDDED_FONT_FAMILY.into();
}

/// Best-effort extraction of an existing working directory path from the active terminal window title
/// (e.g., `kairi@host: ~/kopipe`, `~/projects/app — zsh`, or `C:\Users\kairi\kopipe`).
fn detect_active_terminal_cwd(target: Option<&WindowContext>) -> Option<String> {
    let win = target?;
    let title = win.title.trim();
    if title.is_empty() {
        return None;
    }
    let home = kopipe_core::user_home_dir();
    for raw_tok in title.split(|c: char| c.is_whitespace() || matches!(c, '|' | '—' | '–')) {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ':' | ','));
        if tok.is_empty() {
            continue;
        }
        let candidate = if let Some(rest) = tok.strip_prefix("~/").or_else(|| tok.strip_prefix("~\\"))
        {
            home.as_ref().map(|h| h.join(rest))
        } else if tok == "~" {
            home.clone()
        } else if tok.starts_with('/') || (tok.len() >= 3 && tok.as_bytes()[1] == b':') {
            Some(PathBuf::from(tok))
        } else {
            None
        };
        if let Some(path) = candidate
            && path.is_dir()
        {
            return Some(path.to_string_lossy().to_string());
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::format_bytes;

    #[test]
    fn formats_bytes_and_relative_time() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        let en = super::i18n::L10n(kopipe_core::UiLanguage::En);
        assert_eq!(en.relative_time(100_000, 95_000), "just now");
        assert_eq!(en.relative_time(100_000, 40_000), "1m ago");
        assert_eq!(en.text_size(1, 1), "1 line · 1 char");
        let ja = super::i18n::L10n(kopipe_core::UiLanguage::Ja);
        assert_eq!(ja.relative_time(100_000, 40_000), "1分前");
        assert_eq!(ja.text_size(1, 40), "1 行 · 40 文字");
    }
}
