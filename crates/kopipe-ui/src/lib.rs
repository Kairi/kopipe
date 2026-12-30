mod list_pane;
mod secret_approval;
mod toolbar;
mod window_render;
mod right_pane;
mod actions;
mod forms;
mod server;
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
mod keybindings;
mod link_preview;
mod motion;
mod onboarding;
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
pub use server::{
    EMBEDDED_CJK_FONT_FAMILY, EMBEDDED_FONT_FAMILY, run_ui, run_ui_server, run_ui_welcome,
};
pub(crate) use server::{
    ANNOTATION_FONTS, apply_font_size_to_window, detect_active_terminal_cwd,
    fit_popup_size_to_display, popup_palette,
};
#[cfg(test)]
pub(crate) use server::{EMBEDDED_FONTS, configure_system_fonts};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use server::linux_popup_kind;
#[cfg(test)]
use image_editor::ImageEditTool;
#[cfg(test)]
use kopipe_app::PromptRoleFilter;
use kopipe_app::{
    AppState, Destination, Draft, DraftKind, ListRows, OnMatch, Picked, SearchScope,
    TimelineSource, Undo, backend, display_text, excerpt, i18n, row_title,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{
    Escape as InputEscape, Input, InputEvent, InputState, RopeExt, TextareaState,
};
use gpui_kit::Edges;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image_editor::ImageEditorState;
use kopipe_core::{
    ContentKind, HistoryItem, KopipeConfig, KopipeMatcher, PasteStrategy,
    Snippet, ThemePalette, UiLanguage, WindowContext, WindowContextBackend,
    extract_custom_placeholders, is_first_guess, join_pinyin,
};
use kopipe_ipc::{UiCommand, UiResponse, default_ui_socket_path, send_ui_command};
use kopipe_platform::{PlatformWindowBackend, shorten_display_dir};
use std::collections::HashMap;
use std::path::PathBuf;
use std::thread;
use ulid::Ulid;

pub(crate) fn hex_alpha(hex: u32, alpha: f32) -> Rgba {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba((hex << 8) | a)
}

pub(crate) fn pin_icon(color: Rgba) -> impl IntoElement {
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
        SaveForm,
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

pub(crate) enum PlaceholderField {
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

pub(crate) enum RightPaneMode {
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
        keyword_input: Entity<InputState>,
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
    pub(crate) pending_resize: Option<motion::PendingResize>,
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
    pub(crate) hyprland_click_focus: bool,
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
    /// kopipe can change the keys that open it on this desktop.
    pub(crate) manages_shortcuts: bool,
    pub(crate) shortcuts_inspection: kopipe_core::GlobalShortcutsInspection,
    shortcuts_inspection_task: Option<Task<()>>,
    shortcut_recorder: Option<Subscription>,
    pub(crate) onboarding: Option<kopipe_app::OnboardingState>,
    onboarding_search_input: Entity<InputState>,
    onboarding_focus: FocusHandle,
    onboarding_recording: Option<onboarding::OnboardingShortcutSlot>,
    pub(crate) onboarding_status: Option<String>,
    pub(crate) sync_dashboard: Option<backend::SyncDashboardSnapshot>,
    pub(crate) sync_dashboard_loading: bool,
    sync_dashboard_task: Option<Task<()>>,
    pub(crate) sync_setup: Option<kopipe_core::SyncSetupState>,
    /// The daemon did not answer.
    sync_setup_failed: bool,
    sync_open_machine: Option<String>,
    sync_send_existing: bool,
    sync_focus: Option<settings_view::SyncAct>,
    /// Select the first computer that can connect, once, until a key moves the selection.
    sync_focus_first: bool,
    sync_act_task: Option<Task<()>>,
    sync_poll_task: Option<Task<()>>,
    pub(crate) vault_key_status: Option<kopipe_store::KeyStatus>,
    vault_key_status_task: Option<Task<()>>,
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
        let onboarding_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_l10n.onboarding_search_placeholder())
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
                if window.focused(cx).is_none() && this.is_browsing() {
                    window.focus(&this.search_input.focus_handle(cx), cx);
                }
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
        let onboarding_search_sub = Subscription::join(
            cx.subscribe_in(
                &onboarding_search_input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.sync_onboarding_search(window, cx),
                    InputEvent::PressEnter { .. } => this.onboarding_handle_enter(window, cx),
                    _ => {}
                },
            ),
            follow_composing(&onboarding_search_input, window, cx, |this, w, cx| {
                this.sync_onboarding_search(w, cx);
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
                this.sync_search_input(window, cx);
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
        // Avoid spawning compositor helpers synchronously on popup open; Settings and
        // Onboarding refresh live inspection on a background thread.
        let manages_shortcuts = kopipe_platform::manages_shortcuts();
        let shortcuts_inspection = kopipe_core::GlobalShortcutsInspection {
            desktop: kopipe_platform::desktop(),
            manages_shortcuts,
            toggle: kopipe_core::ShortcutSlotStatus::default(),
            toggle_details: kopipe_core::ShortcutSlotStatus::default(),
            toggle_command: "kopipe toggle".to_owned(),
            details_command: "kopipe toggle --details".to_owned(),
            note: None,
        };
        keybindings::sync_ui_keybindings(&config.keybindings, cx);
        let app = AppState::new(config.clone(), target_window, active_shell_cwd, initial_tab);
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
            pending_resize: None,
            virtual_list: ListState::new(0, ListAlignment::Top, px(80.)),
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
            hyprland_click_focus: false,
            settings_draft: config,
            settings_open: false,
            settings_section: settings_view::SettingsSection::default(),
            settings_focus_idx: 0,
            manages_shortcuts,
            shortcuts_inspection,
            shortcuts_inspection_task: None,
            shortcut_recorder: None,
            onboarding: None,
            onboarding_search_input,
            onboarding_focus: cx.focus_handle(),
            onboarding_recording: None,
            onboarding_status: None,
            settings_focus: cx.focus_handle(),
            settings_search_input,
            settings_query: String::new(),
            settings_search_idx: 0,
            settings_scroll: ScrollHandle::new(),
            settings_status: None,
            sync_dashboard: None,
            sync_dashboard_loading: false,
            sync_dashboard_task: None,
            sync_setup: None,
            sync_setup_failed: false,
            sync_open_machine: None,
            sync_send_existing: true,
            sync_focus: None,
            sync_focus_first: false,
            sync_act_task: None,
            sync_poll_task: None,
            vault_key_status: None,
            vault_key_status_task: None,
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
            _subscriptions: vec![
                sub,
                settings_search_sub,
                onboarding_search_sub,
                keystroke_sub,
                activation_sub,
                view_sub,
            ],
        };
        window_state.fitted_size = window_state.view_size();
        window_state.scroll_list_to_selected();
        window_state
    }

    pub(crate) fn key_label(&self, action: kopipe_core::UiKeyAction) -> String {
        self.app.config.keybindings.get(action).to_string()
    }

    /// The languages write some characters in different shapes. The embedded font has the Japanese ones.
    // shortcut: simplified shapes for Taiwan and Hong Kong too, until the interface has texts for them.
    pub(crate) fn ui_font_fallbacks(&self) -> FontFallbacks {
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

    pub(crate) fn show_toast_with_undo(&mut self, message: String, undo: Option<Undo>, cx: &mut Context<Self>) {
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


    pub(crate) fn blob_path_for(&self, hash: &str) -> PathBuf {
        kopipe_store::BlobStore::blob_path_in(&self.blobs_dir, hash)
    }

    pub(crate) fn image_preview_path(&self, item: &HistoryItem) -> Option<PathBuf> {
        if item.kind != ContentKind::Image {
            return None;
        }
        let path = self.blob_path_for(item.blob_hash.as_deref()?);
        path.is_file().then_some(path)
    }

    pub(crate) fn snippet_image_path(&self, snippet: &Snippet) -> Option<PathBuf> {
        let path = self.blob_path_for(snippet.image_blob_hash.as_deref()?);
        path.is_file().then_some(path)
    }

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DateBucket {
    Today,
    Yesterday,
    ThisWeek,
    Earlier,
}

/// Both times are local, so that yesterday starts at midnight.
pub(crate) fn date_bucket(now_ms: i64, ts_ms: i64) -> DateBucket {
    const DAY_MS: i64 = 86_400_000;
    match now_ms.div_euclid(DAY_MS) - ts_ms.div_euclid(DAY_MS) {
        ..=0 => DateBucket::Today,
        1 => DateBucket::Yesterday,
        2..=6 => DateBucket::ThisWeek,
        _ => DateBucket::Earlier,
    }
}

pub(crate) fn date_bucket_label(bucket: DateBucket, t: i18n::L10n) -> &'static str {
    match bucket {
        DateBucket::Today => t.date_today(),
        DateBucket::Yesterday => t.date_yesterday(),
        DateBucket::ThisWeek => t.date_this_week(),
        DateBucket::Earlier => t.date_earlier(),
    }
}

pub(crate) fn render_date_separator(label: &'static str, first: bool, palette: &ThemePalette) -> AnyElement {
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

pub(crate) fn render_empty_state(
    icon: &'static str,
    message: impl Into<SharedString>,
    loading: bool,
    palette: &ThemePalette,
) -> AnyElement {
    let message: SharedString = message.into();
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

pub(crate) fn make_tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

pub(crate) fn action_button(label: &str, primary: bool, palette: &ThemePalette, id: &'static str) -> Stateful<Div> {
    action_button_with_icon("", label, primary, palette, id)
}

pub(crate) fn action_button_with_icon(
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
pub(crate) fn done_of(message: &str, done: usize, total: usize) -> String {
    match total {
        1 => message.to_owned(),
        _ if done == total => format!("{message} ({total})"),
        _ => format!("{message} ({done} / {total})"),
    }
}

pub(crate) fn bind_kopipe_keys(cx: &mut App) {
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
        KeyBinding::new("ctrl-s", SaveForm, Some("KopipeSettings")),
        KeyBinding::new("ctrl-s", SaveForm, Some("KopipeEditor")),
        KeyBinding::new("ctrl-s", SaveForm, Some("KopipeFormInput")),
        KeyBinding::new("ctrl-s", SaveForm, Some("KopipeSnippetForm")),
        KeyBinding::new("tab", NextCategory, Some("KopipeSnippetForm > KopipeEditor > Input")),
        KeyBinding::new("shift-tab", PrevCategory, Some("KopipeSnippetForm > KopipeEditor > Input")),
        KeyBinding::new("ctrl-s", SaveForm, Some("KopipeImageEdit")),
        KeyBinding::new("ctrl-s", SaveForm, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("KopipeSettingsSearch > Input")),
        KeyBinding::new("left", SettingsStepPrev, Some("KopipeOnboarding")),
        KeyBinding::new("right", SettingsStepNext, Some("KopipeOnboarding")),
        KeyBinding::new("space", SettingsActivate, Some("KopipeOnboarding")),
        KeyBinding::new("alt-left", PrevFolder, Some("KopipeOnboarding")),
        KeyBinding::new("alt-left", PrevFolder, Some("KopipeOnboardingSearch > Input")),
        KeyBinding::new("escape", Quit, Some("KopipeOnboardingSearch > Input")),
        KeyBinding::new("enter", PasteSelected, Some("KopipeOnboardingSearch > Input")),
    ]);
    emacs::bind_keys(cx);
    keybindings::init_applied_keybindings(cx);
}


pub(crate) fn format_bytes(bytes: u64) -> String {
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
