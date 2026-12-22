mod backend;
mod bundles;
mod command_palette;
mod drafts;
mod highlight;
mod history;
mod history_preview;
mod i18n;
mod icons;
mod image_editor;
mod popup;
mod reader_view;
mod selection;
mod settings_view;
mod trash;
mod welcome;
#[cfg(test)]
mod ui_tests;

use backend::{DaemonStatus, load_initial_data};
use drafts::Destination;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{
    Escape as InputEscape, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::*;
#[cfg(target_os = "linux")]
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image_editor::{ImageEditTool, ImageEditorState};
use kopipe_core::{
    BuiltinContext, ColorFormat, ContentKind, CustomPlaceholder, HistoryItem,
    ImageExportFormat, KopipeConfig, KopipeMatcher, PasteStrategy, PlaceholderKind,
    PopupLayoutDirection, SecretSummary, Snippet, SnippetBundle, ThemePalette, UiConfig,
    WindowContext, WindowContextBackend, expand_template, extract_custom_placeholders,
    matches_snippet, parse_color,
};
use kopipe_ipc::{
    UiCommand, UiResponse, bind_ui_listener, default_ui_socket_path, handle_ui_connection,
    send_ui_command,
};
use kopipe_platform::{PlatformWindowBackend, RecentFile, ShellHistoryEntry, shorten_display_dir};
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
        ExtendSelectNext,
        ExtendSelectPrev,
        NextCategory,
        PrevCategory,
        CycleScope,
        TogglePin,
        DeleteSelected,
        ConfirmPurge,
        ConfirmDiscard,
        UndoDelete,
        EditSelected,
        NewSnippet,
        SelectQuery,
        PickColor,
        OpenSettings,
        ToggleCompactMode,
        ToggleExpandPreview,
        OpenReaderView,
        OpenCommandPalette,
        OpenSelectedUrl,
        PasteSelected,
        CopyOnlySelected,
        ConfirmEditPaste,
        SaveEditAndPaste,
        QuickPaste1,
        QuickPaste2,
        QuickPaste3,
        QuickPaste4,
        QuickPaste5,
        QuickPaste6,
        QuickPaste7,
        QuickPaste8,
        QuickPaste9,
        SwitchTab1,
        SwitchTab2,
        SwitchTab3,
        SwitchTab4,
        SwitchTab5,
        SwitchTab6,
        SwitchTab7,
        SwitchTab8,
        SwitchTab9,
        SwitchTab10,
        SwitchTab11,
        SwitchTab12,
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
        ImageUndo,
    ]
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryTab {
    All,
    Pinned,
    Snippets,
    Prompts,
    Timeline,
    Text,
    Images,
    Links,
    Files,
    Shell,
    Colors,
    Secrets,
    Trash,
}

impl CategoryTab {
    pub const ALL: [CategoryTab; 13] = [
        Self::All,
        Self::Pinned,
        Self::Snippets,
        Self::Prompts,
        Self::Timeline,
        Self::Text,
        Self::Images,
        Self::Links,
        Self::Files,
        Self::Shell,
        Self::Colors,
        Self::Secrets,
        Self::Trash,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Pinned => "Pinned",
            Self::Snippets => "Snippets",
            Self::Prompts => "Prompts",
            Self::Timeline => "Timeline",
            Self::Text => "Text",
            Self::Images => "Images",
            Self::Links => "Links",
            Self::Files => "Files",
            Self::Shell => "Shell",
            Self::Colors => "Colors",
            Self::Secrets => "Secrets",
            Self::Trash => "Trash",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Pinned => "pinned",
            Self::Snippets => "snippets",
            Self::Prompts => "prompts",
            Self::Timeline => "timeline",
            Self::Text => "text",
            Self::Images => "images",
            Self::Links => "links",
            Self::Files => "files",
            Self::Shell => "shell",
            Self::Colors => "colors",
            Self::Secrets => "secrets",
            Self::Trash => "trash",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "pinned" => Self::Pinned,
            "snippets" => Self::Snippets,
            "prompts" => Self::Prompts,
            "timeline" => Self::Timeline,
            "text" => Self::Text,
            "images" => Self::Images,
            "links" => Self::Links,
            "files" => Self::Files,
            "shell" => Self::Shell,
            "colors" => Self::Colors,
            "secrets" => Self::Secrets,
            "trash" => Self::Trash,
            _ => Self::All,
        }
    }

    pub fn visible_tabs_from_config(config: &KopipeConfig) -> Vec<Self> {
        let mut tabs: Vec<Self> = config
            .normalized_tabs()
            .into_iter()
            .filter_map(|id| match id.as_str() {
                "all" => Some(Self::All),
                "pinned" => Some(Self::Pinned),
                "snippets" => Some(Self::Snippets),
                "prompts" => Some(Self::Prompts),
                "timeline" => Some(Self::Timeline),
                "text" => Some(Self::Text),
                "images" => Some(Self::Images),
                "links" => Some(Self::Links),
                "files" => Some(Self::Files),
                "shell" => Some(Self::Shell),
                "colors" => Some(Self::Colors),
                "secrets" => Some(Self::Secrets),
                "trash" => Some(Self::Trash),
                _ => None,
            })
            .collect();
        if tabs.is_empty() {
            tabs.push(Self::All);
        }
        tabs
    }

    pub fn next_in(self, tabs: &[Self]) -> Self {
        if tabs.is_empty() {
            return self;
        }
        let idx = tabs.iter().position(|&c| c == self).unwrap_or(0);
        tabs[(idx + 1) % tabs.len()]
    }

    pub fn prev_in(self, tabs: &[Self]) -> Self {
        if tabs.is_empty() {
            return self;
        }
        let idx = tabs.iter().position(|&c| c == self).unwrap_or(0);
        tabs[(idx + tabs.len() - 1) % tabs.len()]
    }

    pub fn matches_history(self, item: &HistoryItem) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => item.pinned,
            Self::Snippets | Self::Files | Self::Shell | Self::Secrets | Self::Timeline => false,
            Self::Prompts => kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()),
            Self::Text => {
                matches!(item.kind, ContentKind::Text | ContentKind::Code)
                    && !kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref())
            }
            Self::Images => item.kind == ContentKind::Image,
            Self::Links => item.kind == ContentKind::Url,
            Self::Colors => item.kind == ContentKind::Color,
            Self::Trash => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    Global,
    CurrentApp,
}

impl SearchScope {
    pub fn next(self) -> Self {
        match self {
            Self::Global => Self::CurrentApp,
            Self::CurrentApp => Self::Global,
        }
    }

    pub fn label_l10n(self, app_class: Option<&str>, t: i18n::L10n, short: bool) -> String {
        match (self, short) {
            (Self::Global, false) => t.scope_global().to_string(),
            (Self::Global, true) => t.scope_global_short().to_string(),
            (Self::CurrentApp, false) => {
                format!("{} ({})", t.scope_app_prefix(), app_class.unwrap_or("any"))
            }
            (Self::CurrentApp, true) => t.scope_app_short().to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PromptRoleFilter {
    #[default]
    All,
    Prompts,
    Responses,
}

#[derive(Debug, Clone)]
enum TimelineSource {
    Clipboard,
    Shell,
}

#[derive(Debug, Clone)]
struct TimelineEntry {
    source: TimelineSource,
    timestamp_ms: i64,
    origin: String,
    text: String,
    history_idx: Option<usize>,
}

// A virtual list owns its row mapping across frames, without copying snippets or commands.
enum ListRows {
    History(Vec<usize>),
    Snippets(Vec<usize>),
    Files(Vec<usize>),
    Shell(Vec<usize>),
    Secrets(Vec<usize>),
    Timeline(Vec<TimelineEntry>),
}

impl ListRows {
    fn len(&self) -> usize {
        match self {
            Self::History(rows) | Self::Snippets(rows) | Self::Files(rows)
            | Self::Shell(rows) | Self::Secrets(rows) => rows.len(),
            Self::Timeline(rows) => rows.len(),
        }
    }
}

fn row_indices<T>(source: &[T], rows: Vec<&T>) -> Vec<usize> {
    rows.into_iter()
        .map(|row| source.element_offset(row).expect("filtered row belongs to source"))
        .collect()
}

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
        item_id: Ulid,
        editor: Entity<TextareaState>,
        initial: Rope,
    },
    InlineImageEdit(ImageEditorState),
    SnippetVariableForm {
        snippet: Snippet,
        placeholders: Vec<CustomPlaceholder>,
        fields: Vec<PlaceholderField>,
        fields_scroll: ScrollHandle,
        strategy: PasteStrategy,
        _subs: Vec<Subscription>,
    },
    NewSnippetForm {
        folder_input: Entity<InputState>,
        title_input: Entity<InputState>,
        body_input: Entity<TextareaState>,
        initial: [Rope; 3],
    },
    NewHistoryForm {
        body_input: Entity<TextareaState>,
        initial: Rope,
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
    pub(crate) palette: ThemePalette,
    pub(crate) preview_opacity: f32,
    pub(crate) preview_font_size: f32,
    pub(crate) preview_width: f32,
    pub(crate) preview_height: f32,
    ui_font: SharedString,
    ui_font_fallbacks: FontFallbacks,
    search_input: Entity<InputState>,
    query: String,
    category: CategoryTab,
    scope: SearchScope,
    _host_id: String,
    hostname: String,
    items: Vec<HistoryItem>,
    history_loaded: bool,
    pending_paste: Option<selection::PendingPaste>,
    history_selection_lost: bool,
    history_search: Option<history::HistorySearch>,
    text_preview: Option<history_preview::TextPreview>,
    virtual_list: ListState,
    trash_load: trash::Load,
    trashed_items: Vec<HistoryItem>,
    snippets: SnippetBundle,
    recent_files: Vec<RecentFile>,
    files_loaded: bool,
    shell_history: Vec<ShellHistoryEntry>,
    shell_loaded: bool,
    shell_scan: Option<Task<()>>,
    secrets: Vec<SecretSummary>,
    secrets_loaded: bool,
    pending_approval: Option<SecretApprovalPrompt>,
    selected_idx: usize,
    daemon_status: DaemonStatus,
    recording_refresh: Option<Task<()>>,
    recording_refresh_pending: bool,
    changing_recording: bool,
    target_window: Option<WindowContext>,
    blobs_dir: PathBuf,
    right_mode: RightPaneMode,
    pending_discard: Option<drafts::DiscardPrompt>,
    layout_direction: PopupLayoutDirection,
    resident: bool,
    pub(crate) config: KopipeConfig,
    pub(crate) settings_open: bool,
    pub(crate) settings_section: settings_view::SettingsSection,
    pub(crate) settings_focus_idx: usize,
    pub(crate) settings_draft: KopipeConfig,
    pub(crate) settings_status: Option<String>,
    compact_mode: bool,
    expanded_preview: bool,
    multi_selected: Vec<usize>,
    color_adjust: (f64, f64, f64),
    url_meta_cache: HashMap<String, Option<backend::UrlMetadata>>,
    revealed_secret: Option<(Ulid, String)>,
    toast: Option<String>,
    last_trashed_id: Option<Ulid>,
    pending_purge: Option<trash::PurgePrompt>,
    prompt_role_filter: PromptRoleFilter,
    image_lightbox: Option<PathBuf>,
    active_shell_cwd: Option<String>,
    list_scroll: ScrollHandle,
    tabs_scroll: ScrollHandle,
    help_scroll: ScrollHandle,
    ctrl_pressed: bool,
    ctrl_used_combo: bool,
    ctrl_hold_gen: u64,
    keybind_overlay_open: bool,
    keybind_overlay_pinned: bool,
    search_help_open: bool,
    one_hand_paste_armed: bool,
    reader_view: Option<reader_view::ReaderState>,
    command_palette: Option<command_palette::CommandPaletteState>,
    bundle_view: Option<Entity<bundles::BundleView>>,
    _subscriptions: Vec<Subscription>,
}

// A user can save a row before the background read finishes.
fn merge_initial_rows<T>(rows: &mut Vec<T>, initial: Vec<T>, id: impl Fn(&T) -> Ulid) {
    if rows.is_empty() {
        *rows = initial;
    } else {
        let saved: std::collections::HashSet<_> = rows.iter().map(&id).collect();
        rows.extend(initial.into_iter().filter(|row| !saved.contains(&id(row))));
    }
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
                .placeholder(init_l10n.search_placeholder())
                .clean_on_escape()
        });
        window.focus(&search_input.focus_handle(cx), cx);

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.revealed_secret = None;
                this.pending_paste = None;
            } else if this.items.is_empty() {
                this.refresh_recording(cx);
            }
        });
        let keystroke_sub = cx.observe_keystrokes(|this, event, _window, cx| {
            if event.keystroke.key != "enter" {
                this.pending_paste = None;
            }
            this.cancel_ctrl_hold(cx);
        });

        let sub = cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.sync_search_input(cx),
                // Enter and Shift+Enter propagate to the popup's paste and copy
                // bindings. Ctrl+Enter also has a dedicated restore action in Trash.
                InputEvent::PressEnter { secondary: true, .. }
                    if (this.category != CategoryTab::Trash || cx.platform_info().is_mac())
                        && matches!(this.right_mode, RightPaneMode::Preview) =>
                {
                    this.paste_selected(&PasteSelected, window, cx);
                }
                _ => {}
            },
        );

        cx.spawn(async move |this, cx| {
            let data = cx
                .background_executor()
                .spawn(async { load_initial_data() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this._host_id = data.host_id;
                this.hostname = data.hostname;
                this.daemon_status = data.status;
                merge_initial_rows(&mut this.items, data.items, |item| item.id);
                // A save during startup has already loaded a newer list.
                if this.snippets.snippets.is_empty() {
                    this.snippets = data.snippets;
                }
                this.history_loaded = true;
                if this.recording_refresh_pending {
                    this.refresh_recording(cx);
                }
                this.show_current_tab();
                this.refresh_history_search(cx);
                this.scroll_list_to_selected();
                this.finish_pending_paste(window, cx);
                cx.notify();
            });
        })
        .detach();
        let blobs_dir = kopipe_core::default_data_dir().join("blobs");
        let ui_font = Theme::global(cx).font_family.clone();
        let ui_font_fallbacks = FontFallbacks::from_fonts(vec![EMBEDDED_CJK_FONT_FAMILY.to_string()]);

        // Scan recent files and shell history off the UI thread so the first frame paints immediately.
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async { backend::load_recent_files() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.recent_files = files;
                this.files_loaded = true;
                this.show_current_tab();
                if this.category == CategoryTab::Files {
                    this.scroll_list_to_selected();
                }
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
                merge_initial_rows(&mut this.secrets, secrets, |secret| secret.id);
                this.secrets_loaded = true;
                this.show_current_tab();
                if this.category == CategoryTab::Secrets {
                    this.scroll_list_to_selected();
                }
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
        let visible_tabs = CategoryTab::visible_tabs_from_config(&config);
        let initial_index = visible_tabs.iter().position(|&t| t == initial_tab).unwrap_or_default();
        let effective_tab = visible_tabs[initial_index];
        let tabs_scroll = ScrollHandle::new();
        tabs_scroll.scroll_to_item(initial_index);
        let initial_scope = match config.ui.default_scope.to_ascii_lowercase().as_str() {
            "app" | "current_app" => SearchScope::CurrentApp,
            _ => SearchScope::Global,
        };

        let compact_mode = config.ui.compact_mode;
        let active_shell_cwd = detect_active_terminal_cwd(target_window.as_ref());
        let window_state = Self {
            palette,
            preview_opacity,
            preview_font_size,
            preview_width,
            preview_height,
            ui_font,
            ui_font_fallbacks,
            search_input,
            query: String::new(),
            category: effective_tab,
            scope: initial_scope,
            _host_id: String::new(),
            hostname: String::new(),
            items: Vec::new(),
            history_loaded: false,
            pending_paste: None,
            history_selection_lost: false,
            history_search: None,
            text_preview: None,
            virtual_list: ListState::new(
                0,
                if layout_direction.is_reversed() {
                    ListAlignment::Bottom
                } else {
                    ListAlignment::Top
                },
                px(80.),
            ),
            trash_load: trash::Load::Idle,
            trashed_items: Vec::new(),
            snippets: SnippetBundle {
                folders: Vec::new(),
                snippets: Vec::new(),
            },
            recent_files: Vec::new(),
            files_loaded: false,
            shell_history: Vec::new(),
            shell_loaded: shell_scan.is_none(),
            shell_scan,
            secrets: Vec::new(),
            secrets_loaded: false,
            pending_approval: None,
            selected_idx: 0,
            daemon_status: DaemonStatus::Offline,
            recording_refresh: None,
            recording_refresh_pending: false,
            changing_recording: false,
            target_window,
            blobs_dir,
            right_mode: RightPaneMode::Preview,
            pending_discard: None,
            layout_direction,
            resident,
            settings_draft: config.clone(),
            config,
            settings_open: false,
            settings_section: settings_view::SettingsSection::default(),
            settings_focus_idx: 0,
            settings_status: None,
            compact_mode,
            expanded_preview: false,
            multi_selected: Vec::new(),
            color_adjust: (0.0, 0.0, 0.0),
            url_meta_cache: HashMap::new(),
            revealed_secret: None,
            toast: None,
            last_trashed_id: None,
            pending_purge: None,
            prompt_role_filter: PromptRoleFilter::All,
            image_lightbox: None,
            active_shell_cwd,
            list_scroll: ScrollHandle::new(),
            tabs_scroll,
            help_scroll: ScrollHandle::new(),
            ctrl_pressed: false,
            ctrl_used_combo: false,
            ctrl_hold_gen: 0,
            keybind_overlay_open: false,
            keybind_overlay_pinned: false,
            search_help_open: false,
            one_hand_paste_armed: false,
            reader_view: None,
            command_palette: None,
            bundle_view: None,
            _subscriptions: vec![sub, keystroke_sub, activation_sub],
        };
        window_state.scroll_list_to_selected();
        window_state
    }

    pub(crate) fn l10n(&self) -> i18n::L10n {
        let raw = if self.settings_open {
            &self.settings_draft.ui.language
        } else {
            &self.config.ui.language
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

    pub(crate) fn row_idle_alpha(&self) -> Rgba {
        if self.preview_opacity >= 0.99 {
            rgb(self.palette.surface)
        } else {
            rgba(0x00000000)
        }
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

    fn show_toast_with_undo(&mut self, message: String, undo: Option<Ulid>, cx: &mut Context<Self>) {
        self.last_trashed_id = undo;
        let duration_secs = if undo.is_some() { 4 } else { 2 };
        self.toast = Some(message.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(duration_secs))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.last_trashed_id == undo && this.toast.as_deref() == Some(message.as_str()) {
                    this.toast = None;
                    this.last_trashed_id = None;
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
        self.compact_mode = !self.compact_mode;
        if self.compact_mode {
            self.expanded_preview = false;
        }
        let label = if self.compact_mode {
            "Compact mode ON"
        } else {
            "2-pane mode ON"
        };
        self.show_toast(label, cx);
    }

    fn toggle_expand_preview(
        &mut self,
        _: &ToggleExpandPreview,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.expanded_preview = !self.expanded_preview;
        if self.expanded_preview {
            self.compact_mode = false;
        }
        self.show_toast(
            if self.expanded_preview {
                "Expanded preview ON"
            } else {
                "2-pane mode ON"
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
        if !matches!(self.right_mode, RightPaneMode::Preview) || self.settings_open {
            return;
        }
        let visible = self.visible_history();
        let idx = self.selected_idx.min(visible.len().saturating_sub(1));
        if let Some(item) = visible.get(idx)
            && item.kind == ContentKind::Url
            && let Some(url) = item.text_content.as_deref()
        {
            backend::open_url(url.trim());
            self.show_toast("Opened URL in browser", cx);
        }
    }


    fn ensure_url_metadata_loaded(&mut self, url: &str, cx: &mut Context<Self>) {
        let key = url.trim().to_string();
        if self.url_meta_cache.contains_key(&key) {
            return;
        }
        self.url_meta_cache.insert(key.clone(), None);
        let fetch_url = key.clone();
        cx.spawn(async move |this, cx| {
            let meta = cx
                .background_executor()
                .spawn(async move { backend::fetch_url_metadata(&fetch_url) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if meta.is_some() {
                    this.url_meta_cache.insert(key, meta);
                } else {
                    this.url_meta_cache.remove(&key);
                    this.show_toast(this.l10n().pick(
                        "No page information available", "ページ情報を取得できませんでした",
                        "无法获取网页信息", "페이지 정보를 가져올 수 없습니다",
                    ), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tab_item_count(&self, tab: CategoryTab) -> usize {
        if tab.is_active_history() {
            let rows = self.current_search().map_or(&self.items, |s| &s.rows);
            let app = self.history_app_filter();
            if tab == CategoryTab::All && app.is_none() {
                return rows.len();
            }
            return rows.iter().filter(|item| {
                tab.matches_history(item)
                    && app.is_none_or(|app| item.source_app.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(app)))
                    && (tab != CategoryTab::Prompts || self.prompt_role_matches(item))
            }).count();
        }
        match tab {
            CategoryTab::Snippets => self.snippets.snippets.len(),
            CategoryTab::Timeline => {
                self.items
                    .iter()
                    .filter(|i| !kopipe_core::is_agent_prompt_or_response(i.source_app.as_deref()))
                    .count()
                    + self.shell_history.len()
            }
            CategoryTab::Files => self.recent_files.len(),
            CategoryTab::Shell => self.shell_history.len(),
            CategoryTab::Secrets => self.secrets.len(),
            CategoryTab::Trash => self.trash_rows().len(),
            _ => unreachable!("active history tabs counted above"),
        }
    }

    pub(crate) fn visible_tabs(&self) -> Vec<CategoryTab> {
        let mut tabs = CategoryTab::visible_tabs_from_config(&self.config);
        // Show the destination of a save even if a custom tab list omits it.
        if !tabs.contains(&self.category) {
            tabs.push(self.category);
        }
        tabs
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

    pub(crate) fn set_preview_window_size(
        &mut self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clamped_w = width.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
        let clamped_h = height.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
        self.preview_width = clamped_w;
        self.preview_height = clamped_h;
        let display_size = cx.primary_display().map(|d| d.bounds().size);
        let (win_w, win_h) = fit_popup_size_to_display(clamped_w, clamped_h, display_size);
        window.resize(size(px(win_w), px(win_h)));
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
                    this.shell_history = commands;
                    this.shell_loaded = true;
                    this.show_current_tab();
                    if matches!(this.category, CategoryTab::Shell | CategoryTab::Timeline) {
                        this.scroll_list_to_selected();
                    }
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
        self.compact_mode = cfg.ui.compact_mode;
        self.preview_opacity = cfg.theme.opacity.clamp(0.55, 1.0);
        let next_font = cfg.ui.clamped_font_size();
        let next_w = cfg.ui.clamped_width();
        let next_h = cfg.ui.clamped_height();
        let size_changed = (self.preview_width - next_w).abs() > 0.5
            || (self.preview_height - next_h).abs() > 0.5;
        self.preview_font_size = next_font;
        self.preview_width = next_w;
        self.preview_height = next_h;
        apply_font_size_to_window(next_font, window, cx);
        if size_changed {
            let display_size = cx.primary_display().map(|d| d.bounds().size);
            let (win_w, win_h) = fit_popup_size_to_display(next_w, next_h, display_size);
            window.resize(size(px(win_w), px(win_h)));
        }
        self.palette = popup_palette(&cfg.theme.preset, kopipe_platform::load_platform_theme(), cx);
        if self.config.features.romaji_search != cfg.features.romaji_search {
            self.reset_search_selection();
        }
        if self.config.features.shell_history != cfg.features.shell_history
            || self.config.sources.shell_history_limit != cfg.sources.shell_history_limit
            || !cfg.features.shell_history && !self.shell_history.is_empty()
        {
            self.shell_history.clear();
            self.shell_scan = Self::scan_commands(&cfg, cx);
            self.shell_loaded = self.shell_scan.is_none();
            if matches!(self.category, CategoryTab::Shell | CategoryTab::Timeline) {
                self.reset_search_selection();
            }
        }
        self.config = cfg.clone();
        self.settings_draft = cfg;
        if let Some(bundle) = &self.bundle_view {
            bundle.update(cx, |bundle, cx| bundle.reload_config(self, cx));
        }
        let visible = CategoryTab::visible_tabs_from_config(&self.config);
        if !visible.contains(&self.category) {
            self.category = visible[0];
            self.reset_search_selection();
            self.scroll_list_to_selected();
        }
    }

    pub(crate) fn close_settings_discard_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_open = false;
        self.settings_status = None;
        self.preview_opacity = self.config.theme.opacity.clamp(0.55, 1.0);
        let saved_font = self.config.ui.clamped_font_size();
        let saved_w = self.config.ui.clamped_width();
        let saved_h = self.config.ui.clamped_height();
        let size_changed = (self.preview_width - saved_w).abs() > 0.5
            || (self.preview_height - saved_h).abs() > 0.5;
        self.preview_font_size = saved_font;
        self.preview_width = saved_w;
        self.preview_height = saved_h;
        apply_font_size_to_window(saved_font, window, cx);
        if size_changed {
            let display_size = cx.primary_display().map(|d| d.bounds().size);
            let (win_w, win_h) = fit_popup_size_to_display(saved_w, saved_h, display_size);
            window.resize(size(px(win_w), px(win_h)));
        }
        self.palette = popup_palette(&self.config.theme.preset, kopipe_platform::load_platform_theme(), cx);
        cx.notify();
    }

    fn toggle_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings_discard_preview(window, cx);
        } else {
            self.settings_draft = self.config.clone();
            self.settings_open = true;
            self.settings_focus_idx = 0;
            self.settings_status = None;
            cx.notify();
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
        self.multi_selected.clear();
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
        if self.resident {
            window.remove_window();
        } else {
            cx.quit();
        }
    }

    fn builtin_context(&self) -> BuiltinContext {
        let latest_clip = self
            .items
            .iter()
            .find(|i| i.kind != ContentKind::Image)
            .and_then(|i| i.text_content.clone())
            .unwrap_or_default();
        BuiltinContext {
            clipboard: latest_clip,
            hostname: self.hostname.clone(),
            now_epoch_secs: None,
        }
    }

    fn active_history_slice(&self) -> &[HistoryItem] {
        if self.category == CategoryTab::Trash {
            self.trash_rows()
        } else if let Some(search) = self.current_search() {
            &search.rows
        } else {
            &self.items
        }
    }

    fn history_app_filter(&self) -> Option<&str> {
        match self.scope {
            SearchScope::CurrentApp => self
                .target_window
                .as_ref()
                .map(|w| w.app_class.as_str())
                .filter(|s| !s.is_empty()),
            SearchScope::Global => None,
        }
    }

    fn prompt_role_matches(&self, item: &HistoryItem) -> bool {
        let suffix = match self.prompt_role_filter {
            PromptRoleFilter::All => return true,
            PromptRoleFilter::Prompts => ":prompt",
            PromptRoleFilter::Responses => ":response",
        };
        item.source_app.as_deref().is_some_and(|app| app.to_ascii_lowercase().ends_with(suffix))
    }

    fn visible_history_indices(&self) -> Vec<usize> {
        let app_filter = self.history_app_filter();
        let query = if self.category != CategoryTab::Trash && self.current_search().is_some() {
            ""
        } else {
            &self.query
        };
        let mut indices = filter_history_indices(
            self.active_history_slice(),
            self.category,
            query,
            app_filter,
            None,
            self.config.features.romaji_search,
        );
        if self.category == CategoryTab::Prompts && self.prompt_role_filter != PromptRoleFilter::All {
            let source = self.active_history_slice();
            indices.retain(|&i| self.prompt_role_matches(&source[i]));
        }
        indices
    }

    fn visible_history(&self) -> Vec<&HistoryItem> {
        let source = self.active_history_slice();
        self.visible_history_indices()
            .into_iter()
            .map(|i| &source[i])
            .collect()
    }

    fn visible_snippets(&self) -> Vec<&Snippet> {
        filter_snippets_with_romaji(
            &self.snippets,
            &self.query,
            self.config.features.romaji_search,
        )
    }

    fn visible_recent_files(&self) -> Vec<&RecentFile> {
        filter_recent_files_with_romaji(
            &self.recent_files,
            &self.query,
            self.config.features.romaji_search,
        )
    }

    fn visible_shell_history(&self) -> Vec<&ShellHistoryEntry> {
        let entries = filter_shell_history_with_romaji(
            &self.shell_history,
            &self.query,
            self.config.features.romaji_search,
        );
        if self.scope == SearchScope::CurrentApp
            && let Some(active_cwd) = self.active_shell_cwd.as_deref()
        {
            let target_lower = active_cwd.to_ascii_lowercase();
            return entries
                .into_iter()
                .filter(|e| {
                    e.cwd
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&target_lower))
                })
                .collect();
        }
        entries
    }

    fn visible_secrets(&self) -> Vec<&SecretSummary> {
        let q = self.query.trim().to_lowercase();
        self.secrets
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.label.to_lowercase().contains(&q)
                    || s.detector.to_lowercase().contains(&q)
                    || s.source_app
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .collect()
    }

    fn visible_timeline(&self) -> Vec<TimelineEntry> {
        if !self.history_loaded || !self.shell_loaded {
            return Vec::new();
        }
        let matcher = KopipeMatcher::with_romaji(&self.query, self.config.features.romaji_search);
        let mut entries = Vec::with_capacity(self.items.len() + self.shell_history.len());
        for (idx, item) in self.items.iter().enumerate() {
            if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) {
                continue;
            }
            let text = item.text_content.clone().unwrap_or_else(|| {
                if item.kind == ContentKind::Image {
                    format!(
                        "[Image {}x{}]",
                        item.image_width.unwrap_or(0),
                        item.image_height.unwrap_or(0)
                    )
                } else {
                    format!("[{}]", item.kind.label())
                }
            });
            let origin = item
                .source_app
                .clone()
                .unwrap_or_else(|| "clipboard".to_string());
            if !matcher.is_empty() && !matcher.matches_item(item) {
                continue;
            }
            entries.push(TimelineEntry {
                source: TimelineSource::Clipboard,
                timestamp_ms: item.last_used_at_ms,
                origin,
                text,
                history_idx: Some(idx),
            });
        }
        let fallback_now = now_ms();
        for (si, sh) in self.shell_history.iter().enumerate() {
            if !matcher.is_empty()
                && !matcher.matches_shell_entry(
                    &sh.command,
                    &sh.shell,
                    sh.cwd.as_deref(),
                    sh.timestamp_ms,
                )
            {
                continue;
            }
            let ts = sh
                .timestamp_ms
                .unwrap_or_else(|| fallback_now - (si as i64) * 60_000);
            let origin = match sh.cwd.as_deref() {
                Some(dir) => format!("{} · {}", sh.shell, shorten_display_dir(dir)),
                None => sh.shell.clone(),
            };
            entries.push(TimelineEntry {
                source: TimelineSource::Shell,
                timestamp_ms: ts,
                origin,
                text: sh.command.clone(),
                history_idx: None,
            });
        }
        entries.sort_by(|a, b| b.timestamp_ms.cmp(&a.timestamp_ms));
        entries.truncate(150);
        entries
    }

    fn visible_rows(&self) -> ListRows {
        match self.category {
            CategoryTab::Snippets => ListRows::Snippets(row_indices(
                &self.snippets.snippets, self.visible_snippets(),
            )),
            CategoryTab::Files => ListRows::Files(row_indices(
                &self.recent_files, self.visible_recent_files(),
            )),
            CategoryTab::Shell => ListRows::Shell(row_indices(
                &self.shell_history, self.visible_shell_history(),
            )),
            CategoryTab::Secrets => ListRows::Secrets(row_indices(
                &self.secrets, self.visible_secrets(),
            )),
            CategoryTab::Timeline => ListRows::Timeline(self.visible_timeline()),
            _ => ListRows::History(self.visible_history_indices()),
        }
    }

    fn visible_len(&self) -> usize {
        self.visible_rows().len()
    }

    fn list_scroll_child_index(&self, logical_idx: usize, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        let clamped = logical_idx.min(len - 1);
        if self.layout_direction.is_reversed() {
            // Child 0 is the flex-1 spacer that keeps short lists hugging the bottom edge.
            Some(len - clamped)
        } else {
            Some(clamped)
        }
    }

    pub(crate) fn scroll_list_to_selected(&self) {
        self.scroll_selection(self.visible_len());
    }

    fn scroll_selection(&self, len: usize) {
        if len > history::STATIC_ROWS {
            self.sync_virtual_list(len);
        } else if let Some(child_idx) = self.list_scroll_child_index(self.selected_idx, len) {
            self.list_scroll.scroll_to_item(child_idx);
        }
    }

    fn folder_name_for(&self, folder_id: Option<Ulid>) -> &str {
        let Some(fid) = folder_id else {
            return "General";
        };
        self.snippets
            .folders
            .iter()
            .find(|f| f.id == fid)
            .map(|f| f.name.as_str())
            .unwrap_or("General")
    }

    fn quick_paste(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) && !self.history_pending() {
            self.activate_index(index, PasteStrategy::Auto, window, cx);
        }
    }

    fn activate_index(
        &mut self,
        index: usize,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_list_action(cx) {
            return;
        }
        let target = self.target_window.clone();
        let write = match self.category {
            CategoryTab::Timeline => {
                let Some(entry) = self.visible_timeline().into_iter().nth(index) else { return };
                if let Some(item) = entry.history_idx.and_then(|hi| self.items.get(hi)) {
                    backend::paste_item(item, strategy, target)
                } else {
                    backend::paste_text(entry.text, strategy, target)
                }
            }
            CategoryTab::Snippets => {
                if let Some(snip) = self.visible_snippets().get(index) {
                    self.activate_snippet((*snip).clone(), strategy, window, cx);
                }
                return;
            }
            CategoryTab::Files => {
                let files = self.visible_recent_files();
                let Some(file) = files.get(index) else { return };
                if strategy == PasteStrategy::CopyOnly {
                    backend::paste_text(file.path.to_string_lossy().to_string(), strategy, target)
                } else {
                    backend::paste_file_uri(file.file_uri.clone(), strategy, target)
                }
            }
            CategoryTab::Shell => {
                let history = self.visible_shell_history();
                let Some(entry) = history.get(index) else { return };
                backend::paste_text(entry.command.clone(), strategy, target)
            }
            CategoryTab::Secrets => {
                let secrets = self.visible_secrets();
                let Some(secret) = secrets.get(index) else { return };
                backend::copy_secret(secret.id, strategy, target)
            }
            _ => {
                let history = self.visible_history();
                let Some(item) = history.get(index) else { return };
                if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref())
                    && let Some(raw) = item.text_content.as_deref()
                {
                    backend::paste_text(kopipe_core::clean_agent_prompt_text(raw), strategy, target)
                } else {
                    backend::paste_item(item, strategy, target)
                }
            }
        };
        self.finish_paste(write, window, cx);
    }

    // A popup shortcut can arrive before the input's Change notification.
    // Apply the edit once so that notification won't cancel the queued paste.
    fn sync_search_input(&mut self, cx: &mut Context<Self>) {
        let text = self.search_input.read(cx).value();
        if self.query != text.as_ref() {
            self.query = text.to_string();
            self.reset_search_selection();
            self.refresh_history_search(cx);
            self.scroll_list_to_selected();
            cx.notify();
        }
    }

    fn set_search_query_text(
        &mut self,
        new_query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query = new_query.clone();
        self.reset_search_selection();
        self.refresh_history_search(cx);
        self.search_input.update(cx, |input, cx| {
            input.set_value(new_query, window, cx);
        });
        window.focus(&self.search_input.focus_handle(cx), cx);
        self.scroll_list_to_selected();
        cx.notify();
    }

    fn insert_search_filter_token(
        &mut self,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.query.trim();
        let next = if cur.is_empty() {
            token.to_string()
        } else if cur.split_whitespace().any(|t| t.eq_ignore_ascii_case(token)) {
            cur.to_string()
        } else {
            format!("{cur} {token}")
        };
        self.set_search_query_text(next, window, cx);
    }

    fn set_shell_dir_filter(
        &mut self,
        dir: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut tokens: Vec<String> = self
            .query
            .split_whitespace()
            .filter(|t| !t.starts_with("dir:") && !t.starts_with("cwd:"))
            .map(ToString::to_string)
            .collect();
        if let Some(d) = dir.filter(|s| !s.trim().is_empty()) {
            let short = shorten_display_dir(d);
            let filter_val = if short.contains(char::is_whitespace) {
                d.rsplit(['/', '\\'])
                    .find(|seg| !seg.is_empty())
                    .unwrap_or(d)
                    .replace(char::is_whitespace, "")
            } else {
                short
            };
            if !filter_val.is_empty() {
                tokens.insert(0, format!("dir:{filter_val}"));
            }
        }
        self.set_search_query_text(tokens.join(" "), window, cx);
    }

    fn active_search_filter_tokens(&self) -> Vec<String> {
        self.query
            .split_whitespace()
            .filter(|tok| is_structured_filter_token(tok))
            .map(ToString::to_string)
            .collect()
    }

    fn remove_search_filter_token(
        &mut self,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self
            .query
            .split_whitespace()
            .filter(|t| !t.eq_ignore_ascii_case(token))
            .collect::<Vec<_>>()
            .join(" ");
        self.set_search_query_text(next, window, cx);
    }

    fn top_shell_dirs(&self, limit: usize) -> Vec<(String, usize)> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for entry in &self.shell_history {
            if let Some(cwd) = entry.cwd.as_deref() {
                let short = shorten_display_dir(cwd);
                *counts.entry(short).or_insert(0) += 1;
            }
        }
        let mut pairs: Vec<(String, usize)> = counts.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        pairs.truncate(limit);
        pairs
    }

    fn activate_snippet(
        &mut self,
        snippet: Snippet,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholders = extract_custom_placeholders(&snippet.body);
        if placeholders.is_empty() {
            let expanded = expand_template(&snippet.body, &BTreeMap::new(), &self.builtin_context());
            let write = backend::paste_text(expanded, strategy, self.target_window.clone());
            if write.is_ok() {
                backend::mark_snippet_used(snippet.id);
            }
            self.finish_paste(write, window, cx);
            return;
        }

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

        self.right_mode = RightPaneMode::SnippetVariableForm {
            snippet,
            placeholders,
            fields,
            fields_scroll: ScrollHandle::new(),
            strategy,
            _subs: subs,
        };
        cx.notify();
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
        let mut values = BTreeMap::new();
        if let RightPaneMode::SnippetVariableForm {
            placeholders,
            fields,
            ..
        } = &self.right_mode
        {
            for (ph, field) in placeholders.iter().zip(fields.iter()) {
                let val = match field {
                    PlaceholderField::Text(ent) => ent.read(cx).value().to_string(),
                    PlaceholderField::Choice { options, selected, .. } => {
                        options.get(*selected).cloned().unwrap_or_default()
                    }
                };
                values.insert(ph.name.clone(), val);
            }
        }
        values
    }

    fn submit_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.collect_snippet_form_values(cx);
        if let RightPaneMode::SnippetVariableForm {
            snippet, strategy, ..
        } = &self.right_mode
        {
            let expanded = expand_template(&snippet.body, &values, &self.builtin_context());
            let write = backend::paste_text(expanded, *strategy, self.target_window.clone());
            if write.is_ok() {
                backend::mark_snippet_used(snippet.id);
            }
            self.finish_paste(write, window, cx);
        }
    }

    fn open_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.category, CategoryTab::Snippets | CategoryTab::Shell) {
            return;
        }
        if self.category == CategoryTab::Files {
            if !self.config.features.image_editor {
                self.show_toast("Image editor disabled in settings", cx);
                return;
            }
            let visible = self.visible_recent_files();
            let Some(file) = visible
                .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                .copied()
            else {
                return;
            };
            if file.is_image
                && let Ok(bytes) = std::fs::read(&file.path)
                && let Ok(state) = ImageEditorState::from_bytes(bytes)
            {
                self.right_mode = RightPaneMode::InlineImageEdit(state);
                cx.notify();
            }
            return;
        }
        let visible = self.visible_history();
        let Some(item) = visible
            .get(self.selected_idx.min(visible.len().saturating_sub(1)))
            .copied()
        else {
            return;
        };
        if item.kind == ContentKind::Image {
            if !self.config.features.image_editor {
                self.show_toast("Image editor disabled in settings", cx);
                return;
            }
            if let Some(hash) = item.blob_hash.as_deref()
                && let Ok(bytes) = std::fs::read(self.blob_path_for(hash))
                && let Ok(state) = ImageEditorState::from_bytes(bytes)
            {
                self.right_mode = RightPaneMode::InlineImageEdit(state);
                cx.notify();
            }
            return;
        }
        let initial = item.text_content.clone().unwrap_or_default();
        let last_line = initial.lines().count().saturating_sub(1) as u32;
        let last_col = initial
            .lines()
            .last()
            .map(|l| l.encode_utf16().count() as u32)
            .unwrap_or(0);
        let item_id = item.id;
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(initial));
        editor.update(cx, |state, cx| {
            state.set_cursor_position(
                gpui_kit::component::input::Position {
                    line: last_line,
                    character: last_col,
                },
                window,
                cx,
            );
        });
        window.focus(&editor.focus_handle(cx), cx);
        let initial = editor.read(cx).text().clone();
        self.right_mode = RightPaneMode::InlineTextEdit { item_id, editor, initial };
        cx.notify();
    }

    // Counts arrive independently and can push the selected tab out of view.
    fn show_current_tab(&self) {
        if let Some(idx) = self.visible_tabs().iter().position(|&tab| tab == self.category) {
            self.tabs_scroll.scroll_to_item(idx);
        }
    }

    fn switch_to_tab_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_select_section(idx, cx);
            return;
        }
        if let Some(&tab) = self.visible_tabs().get(idx) {
            self.switch_to_tab(tab, window, cx);
        }
    }

    fn switch_to_tab(&mut self, tab: CategoryTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::Tab(tab), window, cx) {
            return;
        }
        if let Some(idx) = self.visible_tabs().iter().position(|&t| t == tab) {
            self.category = tab;
            self.reset_search_selection();
            self.scroll_list_to_selected();
            self.tabs_scroll.scroll_to_item(idx);
            if !matches!(self.right_mode, RightPaneMode::Preview) {
                self.exit_right_mode(window, cx);
            } else {
                cx.notify();
            }
        }
    }

    fn save_current_to_file(&mut self, cx: &mut Context<Self>) {
        let export_dir = self.config.ui.resolved_export_dir();
        let res = match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                let text = editor.read(cx).value().to_string();
                kopipe_core::export_text_to_dir(&export_dir, &text)
            }
            RightPaneMode::InlineImageEdit(state) => {
                let ext = state
                    .preview_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png");
                match std::fs::read(&state.preview_path) {
                    Ok(bytes) => kopipe_core::export_bytes_to_dir(&export_dir, ext, &bytes),
                    Err(err) => Err(err.into()),
                }
            }
            _ => {
                if self.category == CategoryTab::Snippets {
                    let visible = self.visible_snippets();
                    if let Some(snip) = visible
                        .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                        .copied()
                    {
                        kopipe_core::export_text_to_dir(&export_dir, &snip.body)
                    } else {
                        return;
                    }
                } else if self.category == CategoryTab::Shell {
                    let visible = self.visible_shell_history();
                    if let Some(entry) = visible
                        .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                        .copied()
                    {
                        kopipe_core::export_text_to_dir(&export_dir, &entry.command)
                    } else {
                        return;
                    }
                } else {
                    let visible = self.visible_history();
                    let Some(item) = visible
                        .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                        .copied()
                    else {
                        return;
                    };
                    if let Some(hash) = item.blob_hash.as_deref() {
                        let blob_path = self.blob_path_for(hash);
                        let ext = if item.mime_types.iter().any(|m| m.contains("jpeg")) {
                            "jpg"
                        } else if item.mime_types.iter().any(|m| m.contains("webp")) {
                            "webp"
                        } else {
                            "png"
                        };
                        match std::fs::read(&blob_path) {
                            Ok(bytes) => kopipe_core::export_bytes_to_dir(&export_dir, ext, &bytes),
                            Err(err) => Err(err.into()),
                        }
                    } else {
                        let text = item.text_content.as_deref().unwrap_or("");
                        kopipe_core::export_text_to_dir(&export_dir, text)
                    }
                }
            }
        };

        match res {
            Ok(path) => {
                let display = path.display().to_string();
                let short = if let Some(home) = kopipe_core::user_home_dir()
                    && let Some(rest) = display.strip_prefix(&home.display().to_string())
                {
                    format!("~{rest}")
                } else {
                    display
                };
                self.show_toast(format!("Saved to {short}"), cx);
            }
            Err(err) => {
                self.show_toast(format!("Export failed: {err}"), cx);
            }
        }
    }

    fn open_in_external_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (item_id, text) = match &self.right_mode {
            RightPaneMode::InlineTextEdit { item_id, editor, .. } => {
                (Some(*item_id), editor.read(cx).value().to_string())
            }
            RightPaneMode::Preview => {
                let visible = self.visible_history();
                let Some(item) = visible
                    .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                    .copied()
                else {
                    return;
                };
                if item.kind == ContentKind::Image {
                    return;
                }
                (Some(item.id), item.text_content.clone().unwrap_or_default())
            }
            _ => return,
        };

        let ext = kopipe_core::infer_text_extension(&text);
        let tmp_path = std::env::temp_dir().join(format!("kopipe-edit-{}.{ext}", Ulid::new()));
        if let Err(err) = std::fs::write(&tmp_path, &text) {
            self.show_toast(format!("Temp file error: {err}"), cx);
            return;
        }

        let default_editor = if cfg!(target_os = "windows") {
            "notepad"
        } else {
            "nvim"
        };
        let editor_cmd = std::env::var("VISUAL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::var("EDITOR").ok().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| default_editor.to_string());
        let original = text;
        let target_window = self.target_window.clone();
        let return_tab = self.category.as_str().to_string();

        thread::spawn(move || {
            let bin = editor_cmd
                .split_whitespace()
                .next()
                .unwrap_or(default_editor)
                .to_ascii_lowercase();
            let base = bin
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(bin.as_str())
                .trim_end_matches(".exe");
            let is_tui = matches!(
                base,
                "nvim" | "vim" | "vi" | "nano" | "hx" | "helix" | "micro" | "emacs"
            );

            let status = if is_tui {
                // Launch TUI editor inside an available terminal emulator.
                #[cfg(target_os = "windows")]
                let terminals: &[(&str, &str)] = &[
                    ("wt.exe", "--"),
                    ("alacritty.exe", "-e"),
                    ("wezterm-gui.exe", "start"),
                ];
                #[cfg(not(target_os = "windows"))]
                let terminals: &[(&str, &str)] = &[
                    ("ghostty", "-e"),
                    ("alacritty", "-e"),
                    ("kitty", "-e"),
                    ("foot", "-e"),
                    ("wezterm", "start"),
                ];
                let mut launched = None;
                for (term, flag) in terminals {
                    let mut cmd = std::process::Command::new(term);
                    cmd.arg(flag);
                    for part in editor_cmd.split_whitespace() {
                        cmd.arg(part);
                    }
                    cmd.arg(&tmp_path);
                    if let Ok(st) = cmd.status() {
                        launched = Some(st);
                        break;
                    }
                }
                launched
            } else {
                let mut parts = editor_cmd.split_whitespace();
                let prog = parts.next().unwrap_or(default_editor);
                let mut cmd = std::process::Command::new(prog);
                for arg in parts {
                    cmd.arg(arg);
                }
                if prog.contains("code") || prog.contains("cursor") || prog.contains("zed") {
                    cmd.arg("--wait");
                }
                cmd.arg(&tmp_path);
                cmd.status().ok()
            };

            if status.is_some_and(|s| s.success())
                && let Ok(edited) = std::fs::read_to_string(&tmp_path)
                && edited != original
            {
                if let Some(id) = item_id {
                    let _ = backend::update_history_text(id, edited.clone());
                }
                if let Err(err) = backend::paste_text(edited, PasteStrategy::CopyOnly, target_window) {
                    eprintln!("kopipe: {err}");
                }
            }
            let _ = std::fs::remove_file(&tmp_path);

            // Reopen kopipe on the original tab after the external editor closes.
            let ui_sock = default_ui_socket_path();
            if !matches!(
                send_ui_command(
                    &ui_sock,
                    &UiCommand::Open {
                        tab: return_tab.clone(),
                    },
                ),
                Ok(UiResponse::Ok)
            ) && let Ok(exe) = std::env::current_exe()
            {
                let _ = std::process::Command::new(exe)
                    .args(["ui", "--tab", &return_tab])
                    .spawn();
            }
        });

        self.close_popup(window, cx);
    }

    fn prepare_add_form(&mut self, tab: CategoryTab) {
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.multi_selected.clear();
        self.compact_mode = false;
        if self.category != tab {
            self.category = tab;
            self.selected_idx = 0;
            self.scroll_list_to_selected();
            self.show_current_tab();
        }
    }

    fn open_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::Snippet, window, cx) {
            return;
        }
        self.open_new_snippet_prefilled(CategoryTab::Snippets, "General", "", "", window, cx);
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
        let t = self.l10n();
        let folder_val = folder.to_string();
        let title_val = title.to_string();
        let body_val = body.to_string();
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
            let s = TextareaState::new(window, cx)
                .placeholder(t.pick(
                    "Text, e.g. Hello {{name}}",
                    "本文（例　{{name}} さん、こんにちは）",
                    "正文，例如 {{name}}，你好",
                    "본문 (예시　{{name}}님 안녕하세요)",
                ));
            if body_val.is_empty() {
                s
            } else {
                s.default_value(body_val)
            }
        });
        window.focus(&title_input.focus_handle(cx), cx);
        self.prepare_add_form(source_tab);
        self.right_mode = RightPaneMode::NewSnippetForm {
            initial: [
                folder_input.read(cx).text().clone(),
                title_input.read(cx).text().clone(),
                body_input.read(cx).text().clone(),
            ],
            folder_input,
            title_input,
            body_input,
        };
        cx.notify();
    }

    fn save_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::NewSnippetForm { folder_input, title_input, body_input, .. } =
            &self.right_mode else { return };
        let t = self.l10n();
        let title = title_input.read(cx).value();
        if title.trim().is_empty() {
            window.focus(&title_input.focus_handle(cx), cx);
            self.show_toast(t.pick(
                "Enter a title", "タイトルを入力してください", "请输入标题", "제목을 입력하세요",
            ), cx);
            return;
        }
        let body = body_input.read(cx).value();
        if body.trim().is_empty() {
            window.focus(&body_input.focus_handle(cx), cx);
            self.show_toast(t.pick(
                "Enter the snippet text", "本文を入力してください", "请输入片段正文", "스니펫 본문을 입력하세요",
            ), cx);
            return;
        }
        let folder = folder_input.read(cx).value();
        let folder = (!folder.trim().is_empty()).then(|| folder.trim().to_string());
        if let Some(saved) =
            backend::upsert_snippet(folder, title.trim().to_string(), body.to_string())
        {
            self.category = CategoryTab::Snippets;
            self.snippets = backend::reload_snippets();
            // A new snippet can rank below the popup's visible rows by use count.
            let id = saved.id;
            self.snippets.snippets.retain(|snippet| snippet.id != id);
            self.snippets.snippets.insert(0, saved);
            let index = self.visible_snippets().iter().position(|s| s.id == id);
            self.select_saved_row(index, window, cx);
            self.show_toast(t.pick(
                "Snippet saved", "スニペットを保存しました", "已保存片段", "스니펫을 저장했습니다",
            ), cx);
        } else {
            self.show_toast(t.pick(
                "Couldn’t confirm the save. Check Snippets.",
                "保存を確認できません。スニペットを確認してください",
                "无法确认保存。请检查片段列表", "저장 여부를 확인할 수 없습니다. 스니펫을 확인하세요",
            ), cx);
        }
    }

    fn select_saved_row(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_paste = None;
        self.one_hand_paste_armed = false;
        self.history_selection_lost = false;
        self.multi_selected.clear();
        if let Some(index) = index {
            self.selected_idx = index;
            self.anchor_history_cursor();
            self.scroll_list_to_selected();
        } else {
            self.set_search_query_text(String::new(), window, cx);
        }
        self.exit_right_mode(window, cx);
    }

    fn open_new_history_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::History, window, cx) {
            return;
        }
        let initial = self.query.trim().to_string();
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
        self.prepare_add_form(self.category);
        let initial = body_input.read(cx).text().clone();
        self.right_mode = RightPaneMode::NewHistoryForm { body_input, initial };
        cx.notify();
    }

    fn save_new_history_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = match &self.right_mode {
            RightPaneMode::NewHistoryForm { body_input, .. } => body_input.read(cx).value().to_string(),
            _ => return,
        };
        let source_app = if self.category == CategoryTab::Prompts {
            "agent:prompt"
        } else {
            "kopipe-ui"
        };
        let item = match backend::add_history_text(body, source_app) {
            Ok(item) => item,
            Err(err) => return self.history_save_failed(err, cx),
        };
        let id = item.id;
        let accepts = |tab: &CategoryTab| tab.is_active_history() && tab.matches_history(&item);
        if !accepts(&self.category) {
            self.category = self.visible_tabs().into_iter().find(accepts).unwrap_or(CategoryTab::All);
        }
        if self.category == CategoryTab::Prompts && !self.prompt_role_matches(&item) {
            self.prompt_role_filter = PromptRoleFilter::All;
        }
        if self.history_app_filter().is_some_and(|app| !app.eq_ignore_ascii_case(source_app)) {
            self.scope = SearchScope::Global;
        }
        self.items.retain(|i| i.id != id);
        self.items.insert(0, item);
        // Discard the previous result set before locating the new ID. A late
        // full scan must follow this choice even if an older pin outranks it.
        self.history_search = None;
        self.refresh_history_search(cx);
        let index = self.visible_history().iter().position(|row| row.id == id);
        self.select_saved_row(index, window, cx);
        self.show_toast(self.l10n().pick(
            "Added record to History", "履歴に追加しました", "已添加至历史记录", "기록에 추가했습니다",
        ), cx);
    }

    fn save_inline_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::InlineTextEdit { item_id, editor, initial } = &mut self.right_mode else {
            return;
        };
        let text = editor.read(cx).value().to_string();
        let updated = match backend::update_history_text(*item_id, text.clone()) {
            Ok(item) => item,
            Err(err) => return self.history_save_failed(err, cx),
        };
        let write = backend::paste_text(text, PasteStrategy::Auto, self.target_window.clone());
        if let Err(err) = write {
            // The save already committed. Esc must not prompt to discard the saved edit.
            *initial = editor.read(cx).text().clone();
            self.patch_history_item(updated.id, |item| item.clone_from(&updated), cx);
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
                "Possible secret. Use the Secrets tab instead of History.",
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
                "Could not save to History. Please try again.",
                "履歴に保存できませんでした。もう一度お試しください",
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
        self.prepare_add_form(CategoryTab::Secrets);
        self.right_mode = RightPaneMode::NewSecretForm {
            label_input,
            value_input,
        };
        cx.notify();
    }

    fn save_new_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::NewSecretForm { label_input, value_input } = &self.right_mode else {
            return;
        };
        let t = self.l10n();
        let label = label_input.read(cx).value();
        if label.trim().is_empty() {
            window.focus(&label_input.focus_handle(cx), cx);
            self.show_toast(t.pick(
                "Enter a label", "名前を入力してください", "请输入名称", "이름을 입력하세요",
            ), cx);
            return;
        }
        let value = value_input.read(cx).value();
        if value.trim().is_empty() {
            window.focus(&value_input.focus_handle(cx), cx);
            self.show_toast(t.pick(
                "Enter a secret value", "シークレットの値を入力してください",
                "请输入密钥值", "시크릿 값을 입력하세요",
            ), cx);
            return;
        }
        if let Some(sec) = backend::add_secret(label.trim().to_string(), value.to_string()) {
            let id = sec.id;
            self.secrets.retain(|s| s.id != id);
            self.secrets.insert(0, sec);
            self.revealed_secret = None;
            let index = self.visible_secrets().iter().position(|s| s.id == id);
            self.select_saved_row(index, window, cx);
            self.show_toast(t.pick(
                "Saved to Vault", "Vault に保存しました", "已保存到保险库", "볼트에 저장했습니다",
            ), cx);
        } else {
            self.show_toast(t.pick(
                "Couldn’t confirm the save. Check the Vault.",
                "保存を確認できません。Vault を確認してください",
                "无法确认保存。请检查保险库", "저장 여부를 확인할 수 없습니다. 볼트를 확인하세요",
            ), cx);
        }
    }

    fn exit_right_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.right_mode = RightPaneMode::Preview;
        self.show_current_tab();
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
        self.pending_paste = None;
        let len = self.visible_len();
        if self.waiting_for_best_match() || (len == 0 && self.history_pending()) {
            self.pending_paste = Some(selection::PendingPaste::new(self, strategy));
            return;
        }
        if self.selected_idx >= len
            || self.multi_selected.iter().any(|&idx| idx >= len)
            || (self.category.is_active_history() && self.history_selection_lost)
        {
            return;
        }
        if self.multi_selected.len() > 1 {
            if let Some(text) = self.selected_text() {
                let write = backend::paste_text(text, strategy, self.target_window.clone());
                self.finish_paste(write, window, cx);
            } else {
                self.show_toast(self.batch_paste_hint(), cx);
            }
            return;
        }
        self.activate_index(self.selected_idx, strategy, window, cx);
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
            self.settings_move_item(1, cx);
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        let len = self.visible_len();
        if len > 0 {
            self.anchor_history_cursor();
            self.multi_selected.clear();
            self.color_adjust = (0.0, 0.0, 0.0);
            self.selected_idx = if self.layout_direction.is_reversed() {
                (self.selected_idx + len - 1) % len
            } else {
                (self.selected_idx + 1) % len
            };
            self.scroll_selection(len);
            cx.notify();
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
            self.settings_move_item(-1, cx);
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        let len = self.visible_len();
        if len > 0 {
            self.anchor_history_cursor();
            self.multi_selected.clear();
            self.color_adjust = (0.0, 0.0, 0.0);
            self.selected_idx = if self.layout_direction.is_reversed() {
                (self.selected_idx + 1) % len
            } else {
                (self.selected_idx + len - 1) % len
            };
            self.scroll_selection(len);
            cx.notify();
        }
    }

    fn next_category(&mut self, _: &NextCategory, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_move_section(1, cx);
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.right_mode.cycle_field(false, window, cx);
            return;
        }
        let tabs = self.visible_tabs();
        self.category = self.category.next_in(&tabs);
        self.reset_search_selection();
        self.scroll_list_to_selected();
        if let Some(idx) = tabs.iter().position(|&t| t == self.category) {
            self.tabs_scroll.scroll_to_item(idx);
        }
        cx.notify();
    }

    fn prev_category(&mut self, _: &PrevCategory, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_move_section(-1, cx);
            return;
        }
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.right_mode.cycle_field(true, window, cx);
            return;
        }
        let tabs = self.visible_tabs();
        self.category = self.category.prev_in(&tabs);
        self.reset_search_selection();
        self.scroll_list_to_selected();
        if let Some(idx) = tabs.iter().position(|&t| t == self.category) {
            self.tabs_scroll.scroll_to_item(idx);
        }
        cx.notify();
    }

    fn cycle_scope(&mut self, _: &CycleScope, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        self.scope = self.scope.next();
        self.reset_search_selection();
        self.scroll_list_to_selected();
        cx.notify();
    }

    fn toggle_pin(&mut self, _: &TogglePin, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.save_settings_draft(window, cx);
            return;
        }
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { .. } => {
                self.save_inline_text_edit(window, cx);
                return;
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                let write = backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.target_window.clone(),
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

        if self.category == CategoryTab::Secrets {
            let visible = self.visible_secrets();
            let Some(sec) = visible
                .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                .copied()
            else {
                return;
            };
            let id = sec.id;
            if let Some(pinned) = backend::toggle_secret_pin(id) {
                if let Some(entry) = self.secrets.iter_mut().find(|s| s.id == id) {
                    entry.pinned = pinned;
                }
                cx.notify();
            }
            return;
        }
        if matches!(
            self.category,
            CategoryTab::Snippets | CategoryTab::Files | CategoryTab::Shell | CategoryTab::Trash
        ) {
            return;
        }
        let visible = self.visible_history();
        let Some(item) = visible.get(self.selected_idx) else {
            return;
        };
        let id = item.id;
        if let Some(pinned) = backend::toggle_pin(id) {
            self.patch_history_item(id, |row| row.pinned = pinned, cx);
            cx.notify();
        }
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
            || self.pending_purge.is_some()
        {
            return;
        }
        if matches!(self.category, CategoryTab::Files | CategoryTab::Shell) {
            return;
        }
        if self.category == CategoryTab::Secrets {
            if let Some(secret) = self.visible_secrets().get(self.selected_idx) {
                let target = trash::PurgeTarget::Secret {
                    id: secret.id,
                    label: secret.label.clone(),
                };
                self.ask_purge(target, window, cx);
            }
        } else if self.category == CategoryTab::Snippets {
            if let Some(snippet) = self.visible_snippets().get(self.selected_idx) {
                let target = trash::PurgeTarget::Snippet {
                    id: snippet.id,
                    title: snippet.title.clone(),
                };
                self.ask_purge(target, window, cx);
            }
        } else {
            let Some(&item) = self.visible_history().get(self.selected_idx) else {
                return;
            };
            let id = item.id;
            if self.category == CategoryTab::Trash {
                self.ask_clip_purge(id, window, cx);
                return;
            }
            let t = self.l10n();
            if !backend::delete_history_item(id) {
                self.show_toast(t.pick(
                    "Could not move to Trash", "ゴミ箱に移動できませんでした",
                    "无法移至回收站", "휴지통으로 이동하지 못했습니다",
                ), cx);
                return;
            }
            let mut removed = item.clone();
            self.items.retain(|i| i.id != id);
            if let Some(search) = self.history_search.as_mut() {
                search.rows.retain(|row| row.id != id);
            }
            self.multi_selected.clear();
            self.one_hand_paste_armed = false;
            removed.deleted_at_ms = Some(now_ms());
            self.cancel_trash_load();
            self.trashed_items.insert(0, removed);
            self.history_changed(cx);
            let msg = t.pick("Moved to Trash", "ゴミ箱に移動しました", "已移至回收站", "휴지통으로 이동했습니다");
            self.show_toast_with_undo(msg.into(), Some(id), cx);
            self.clamp_after_removal(cx);
        }
    }

    fn clamp_after_removal(&mut self, cx: &mut Context<Self>) {
        let len = self.visible_len();
        self.selected_idx = self.selected_idx.min(len.saturating_sub(1));
        self.scroll_selection(len);
        cx.notify();
    }

    fn restore_trashed_item(&mut self, id: Ulid, cx: &mut Context<Self>) {
        let t = self.l10n();
        let Some(pos) = self.trashed_items.iter().position(|i| i.id == id) else {
            return;
        };
        if !backend::restore_history_item(id) {
            let msg = t.pick("Could not restore", "復元できませんでした", "无法恢复", "복원하지 못했습니다");
            self.show_toast_with_undo(msg.into(), self.last_trashed_id, cx);
            return;
        }
        self.cancel_trash_load();
        // Undo can restore a visible row above a different selection.
        if self.category == CategoryTab::Trash
            && self.selected_idx > 0
            && self.visible_history_indices().into_iter().take(self.selected_idx).any(|i| i == pos)
        {
            self.selected_idx -= 1;
        }
        let mut item = self.trashed_items.remove(pos);
        item.deleted_at_ms = None;
        item.last_used_at_ms = now_ms();
        self.items.insert(0, item);
        self.multi_selected.clear();
        self.history_changed(cx);
        self.clamp_after_removal(cx);
        self.show_toast(t.pick(
            "Restored from Trash", "復元しました", "已从回收站恢复", "휴지통에서 복원했습니다",
        ), cx);
    }

    fn edit_selected(&mut self, _: &EditSelected, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.open_inline_edit(window, cx);
        }
    }

    fn new_snippet_action(&mut self, _: &NewSnippet, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
            match self.category {
                CategoryTab::Snippets => self.open_new_snippet_form(window, cx),
                CategoryTab::Secrets => self.open_new_secret_form(window, cx),
                _ => self.open_new_history_form(window, cx),
            }
        }
    }

    fn pick_color_action(&mut self, _: &PickColor, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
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
        if matches!(self.right_mode, RightPaneMode::Preview) {
            backend::spawn_unselectable_text_grabber();
            self.close_popup(window, cx);
        }
    }

    fn one_hand_cycle(&mut self, _: &OneHandCycle, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        let len = self.visible_len();
        if len == 0 {
            return;
        }
        self.anchor_history_cursor();
        if !self.one_hand_paste_armed {
            self.one_hand_paste_armed = true;
            if len > 1 {
                self.selected_idx = (self.selected_idx + 1) % len;
            }
        } else {
            self.selected_idx = (self.selected_idx + 1) % len;
        }
        self.multi_selected.clear();
        self.scroll_selection(len);
        cx.notify();
    }


    fn promote_prompt_action(
        &mut self,
        _: &PromotePrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        let visible = self.visible_history();
        let Some(item) = visible
            .get(self.selected_idx.min(visible.len().saturating_sub(1)))
            .copied()
        else {
            return;
        };
        let Some(text) = item.text_content.as_deref().filter(|t| !t.trim().is_empty()) else {
            self.show_toast("Selected item has no text to promote", cx);
            return;
        };
        let (title, tpl) = kopipe_core::promote_prompt_to_snippet_template(text);
        self.open_new_snippet_prefilled(self.category, "Prompts", &title, &tpl, window, cx);
        self.show_toast("Extracted {{placeholders}} — review & save snippet", cx);
    }

    fn confirm_edit_paste(
        &mut self,
        _: &ConfirmEditPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                let text = editor.read(cx).value().to_string();
                let write = backend::paste_text(text, PasteStrategy::Auto, self.target_window.clone());
                self.finish_paste(write, window, cx);
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                let write = backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.target_window.clone(),
                    false,
                );
                self.finish_paste(write, window, cx);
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
                if self.category == CategoryTab::Trash
                    && self.pending_approval.is_none()
                    && !self.settings_open
                    && self.command_palette.is_none()
                    && self.reader_view.is_none()
                    && self.image_lightbox.is_none()
                    && let Some(&item) = self.visible_history().get(self.selected_idx)
                {
                    self.restore_trashed_item(item.id, cx);
                }
            }
        }
    }

    fn save_edit_and_paste(
        &mut self,
        _: &SaveEditAndPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_pin(&TogglePin, window, cx);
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
            let target = self.target_window.clone();
            let write = backend::paste_text(text, PasteStrategy::Auto, target);
            self.finish_paste(write, window, cx);
            return;
        }
        if self.settings_open {
            self.settings_activate_focused_item(window, cx);
            return;
        }
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.sync_search_input(cx);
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
        if let Some(reader) = &self.reader_view {
            let text = reader.text.clone();
            let target = self.target_window.clone();
            let write = backend::paste_text(text, PasteStrategy::CopyOnly, target);
            self.show_copy_result(write, "Copied full text", cx);
            return;
        }
        if !self.settings_open && matches!(self.right_mode, RightPaneMode::Preview) {
            self.sync_search_input(cx);
            self.activate_selected(PasteStrategy::CopyOnly, window, cx);
        }
    }

    fn handle_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Paco-style one-handed consecutive paste: release Alt after cycling with Alt+V to paste immediately.
        if self.one_hand_paste_armed && !event.modifiers.alt {
            self.one_hand_paste_armed = false;
            self.activate_selected(PasteStrategy::Auto, window, cx);
            return;
        }

        let only_ctrl = event.modifiers.control
            && !event.modifiers.alt
            && !event.modifiers.shift
            && !event.modifiers.platform;
        if only_ctrl {
            if !self.ctrl_pressed {
                self.ctrl_pressed = true;
                self.ctrl_used_combo = false;
                self.ctrl_hold_gen = self.ctrl_hold_gen.wrapping_add(1);
                let hold_gen = self.ctrl_hold_gen;
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(500))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if this.ctrl_pressed
                            && !this.ctrl_used_combo
                            && this.ctrl_hold_gen == hold_gen
                        {
                            this.keybind_overlay_open = true;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        } else {
            self.ctrl_pressed = false;
            self.ctrl_used_combo = false;
            self.ctrl_hold_gen = self.ctrl_hold_gen.wrapping_add(1);
            if self.keybind_overlay_open && !self.keybind_overlay_pinned {
                self.keybind_overlay_open = false;
                cx.notify();
            }
        }
    }

    fn cancel_ctrl_hold(&mut self, cx: &mut Context<Self>) {
        self.ctrl_used_combo = true;
        self.ctrl_hold_gen = self.ctrl_hold_gen.wrapping_add(1);
        if self.keybind_overlay_open && !self.keybind_overlay_pinned {
            self.keybind_overlay_open = false;
            cx.notify();
        }
    }

    fn toggle_keybind_overlay(&mut self, cx: &mut Context<Self>) {
        if self.keybind_overlay_open {
            self.keybind_overlay_open = false;
            self.keybind_overlay_pinned = false;
        } else {
            self.keybind_overlay_open = true;
            self.keybind_overlay_pinned = true;
        }
        cx.notify();
    }

    fn render_keybind_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = &self.palette;
        let t = self.l10n();
        let (ctx_title, ctx_rows): (&str, Vec<(&str, &str)>) = if self.command_palette.is_some() {
            (
                t.help_ctx_title("palette"),
                vec![
                    ("Type to filter", "Search all actions, tabs & languages (Romaji/CJK supported)"),
                    ("↑ / ↓ or Ctrl+P/N", "Move command selection"),
                    ("Enter", "Execute selected command"),
                    ("Esc", "Close Command Palette"),
                ],
            )
        } else if self.reader_view.is_some() {
            (
                t.help_ctx_title("reader"),
                vec![
                    ("j / k or ↑ / ↓", "Scroll line by line"),
                    ("Space / b or PgDn/PgUp", "Scroll page down / up"),
                    ("g / G or Home / End", "Jump to top / bottom"),
                    ("/ · n / N", "Find in text · Next / Prev match"),
                    ("w · l · + / -", "Wrap · Line numbers · Font size"),
                    ("y · Enter · e · q/Esc", "Copy · Paste · Edit · Close"),
                ],
            )
        } else if self.settings_open {
            (
                t.help_ctx_title("settings"),
                vec![
                    ("Tab / Ctrl+1–6", t.settings_kbd_hint()),
                    ("↑ / ↓ · Enter", "Focus & toggle/cycle setting"),
                    ("Ctrl+S", t.save_and_apply()),
                    ("Ctrl+, / Esc", t.close()),
                ],
            )
        } else {
            match &self.right_mode {
                RightPaneMode::InlineTextEdit { .. } => (
                    t.help_ctx_title("text_edit"),
                    vec![
                        ("Enter", "Insert newline"),
                        ("Ctrl+Enter", "Paste edited text"),
                        ("Ctrl+S", "Save edit to history & paste"),
                        ("Ctrl+Shift+E", "Open in external $EDITOR"),
                        ("Ctrl+Shift+S", "Export text to file"),
                        ("Esc", "Cancel and return to preview"),
                    ],
                ),
                RightPaneMode::InlineImageEdit(_) => (
                    t.help_ctx_title("img_edit"),
                    vec![
                        ("1 / 2 / 3 / 4", "Crop / Highlight / Mosaic / Arrow tool"),
                        ("Drag on image", "Apply selected tool to region"),
                        ("Ctrl+Z", "Undo last edit"),
                        ("Resize & Format", "25%–100% (±10%), PNG / JPEG (Q60–Q95) / WebP"),
                        ("Ctrl+Enter", "Paste edited image"),
                        ("Esc", "Cancel and return to preview"),
                    ],
                ),
                RightPaneMode::NewHistoryForm { .. } => (
                    t.help_ctx_title("new_hist"),
                    vec![
                        ("Enter", "Insert newline"),
                        ("Ctrl+Enter / Ctrl+S", "Save record to History"),
                        ("As Snippet / As Secret", "Switch record type in header"),
                        ("Esc", "Cancel and return"),
                    ],
                ),
                RightPaneMode::NewSnippetForm { .. } => (
                    t.help_ctx_title("new_snip"),
                    vec![
                        ("{{name:default}}", "Define fillable text placeholder"),
                        ("{{env|dev|stg|prod}}", "Define selectable dropdown placeholder"),
                        ("Ctrl+Enter / Ctrl+S", "Save snippet"),
                        ("Esc", "Cancel and return"),
                    ],
                ),
                RightPaneMode::NewSecretForm { .. } => (
                    t.help_ctx_title("new_sec"),
                    vec![
                        ("Tab / Shift+Tab", t.pick(
                            "Move between label and value", "名前と値を移動", "切换名称与密钥值", "이름과 값 사이 이동",
                        )),
                        ("Ctrl+Enter / Ctrl+S", t.pick(
                            "Save locally in plain text", "この端末に平文で保存", "在本机以明文保存", "이 기기에 평문으로 저장",
                        )),
                        ("Esc", t.cancel_btn()),
                    ],
                ),
                RightPaneMode::SnippetVariableForm { strategy, .. } => (
                    t.help_ctx_title("snip_var"),
                    vec![
                        ("Tab / Shift+Tab", t.pick(
                            "Move between fields", "入力欄を移動", "切换字段", "입력란 이동",
                        )),
                        ("← → / ↑ ↓", t.pick(
                            "Change the selected option", "選択肢を切り替え", "切换选项", "선택 항목 변경",
                        )),
                        ("Enter / Ctrl+Enter", if *strategy == PasteStrategy::CopyOnly {
                            t.copy_btn()
                        } else {
                            t.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                        }),
                        ("Esc", t.cancel_btn()),
                    ],
                ),
                RightPaneMode::Preview => match self.category {
                    CategoryTab::Trash => (
                        t.help_ctx_title("trash"),
                        vec![
                            ("Ctrl+Enter", "Move item back to active history"),
                            ("Ctrl+D", t.review_deletion()),
                            ("Ctrl+Shift+D / Esc", t.confirm_cancel_deletion()),
                            ("Enter / ⇧Enter", "Paste / Copy without restoring"),
                        ],
                    ),
                    CategoryTab::Secrets => (
                        t.help_ctx_title("secrets"),
                        vec![
                            ("Ctrl+Shift+A", t.cmd_new_secret()),
                            ("Ctrl+S", t.cmd_toggle_pin()),
                            ("Ctrl+D", t.review_deletion()),
                            ("Ctrl+Shift+D / Esc", t.confirm_cancel_deletion()),
                            ("Enter / ⇧Enter", t.pick(
                                "Paste / copy the full value", "値を貼り付け / コピー", "粘贴 / 复制完整密钥值", "전체 값 붙여넣기 / 복사",
                            )),
                        ],
                    ),
                    CategoryTab::Prompts => (
                        t.help_ctx_title("prompts"),
                        vec![
                            ("Ctrl+T", "Promote prompt to {{file}}/{{url}} Snippet"),
                            ("Ctrl+B", t.cmd_agent_bundle()),
                            ("Enter / ⇧Enter", "Paste / Copy prompt"),
                        ],
                    ),
                    CategoryTab::Timeline => (
                        t.help_ctx_title("timeline"),
                        vec![
                            ("Type to filter", "Search across clipboard & shell (after:, dir:)"),
                            ("↑/↓ or Ctrl+P/N", "Walk chronological working memory"),
                            ("Enter / ⇧Enter", "Paste / Copy selected timeline entry"),
                        ],
                    ),
                    CategoryTab::Snippets => (
                        t.help_ctx_title("snippets"),
                        vec![
                            ("Ctrl+A", "Create new Snippet template"),
                            ("Enter", "Fill {{placeholders}} & paste"),
                            ("Ctrl+D", t.review_deletion()),
                            ("Ctrl+Shift+D / Esc", t.confirm_cancel_deletion()),
                        ],
                    ),
                    CategoryTab::Images => (
                        t.help_ctx_title("images"),
                        vec![
                            ("Ctrl+E", "Open Image Editor (Mosaic / Crop / Resize / JPG)"),
                            ("OCR Extract Text", "Index & copy text from screenshot"),
                            ("Ctrl+Shift+O", "Grab unselectable text from screen"),
                        ],
                    ),
                    _ => (
                        t.help_ctx_title("history"),
                        vec![
                            ("Enter / ⇧Enter", t.help_nav_desc(2)),
                            ("Alt+V (hold Alt)", t.help_nav_desc(4)),
                            ("Shift+↑/↓ + Ctrl+B", t.cmd_agent_bundle()),
                            ("Ctrl+A / Ctrl+E", t.help_agent_desc(2)),
                            ("Ctrl+S / Ctrl+D", "Pin / Trash"),
                        ],
                    ),
                },
            }
        };

        let ctx_icon: &'static str = if self.command_palette.is_some() {
            icons::COMMAND
        } else if self.reader_view.is_some() {
            icons::READER
        } else if self.settings_open {
            icons::SETTINGS
        } else {
            match &self.right_mode {
                RightPaneMode::InlineTextEdit { .. } => icons::PENCIL,
                RightPaneMode::InlineImageEdit(_) => icons::IMAGE,
                RightPaneMode::NewHistoryForm { .. } => icons::PLUS,
                RightPaneMode::NewSnippetForm { .. } | RightPaneMode::SnippetVariableForm { .. } => {
                    icons::SNIPPET
                }
                RightPaneMode::NewSecretForm { .. } => icons::LOCK,
                RightPaneMode::Preview => icons::category_icon(self.category),
            }
        };
        let nav_rows = [
            ("↑ / ↓ or Ctrl+P/N", t.help_nav_desc(0)),
            ("Shift+↑ / ↓", t.help_nav_desc(1)),
            ("Enter / ⇧Enter", t.help_nav_desc(2)),
            ("Alt+1 .. 9", t.help_nav_desc(3)),
            ("Alt+V (hold Alt)", t.help_nav_desc(4)),
            ("Esc", t.help_nav_desc(5)),
        ];
        let search_rows = [
            ("Tab / Shift+Tab", t.help_search_desc(0)),
            ("Ctrl+1 .. 9", t.help_search_desc(1)),
            ("Ctrl+0 / - / =", t.help_search_desc(2)),
            ("Ctrl+F", t.help_search_desc(3)),
            ("CJK ↔ EN", t.help_search_desc(4)),
            ("app: / uses:> / after:", t.help_search_desc(5)),
            ("after:YYYY-MM-DD / before:", "Date range (e.g. after:24h, after:today, before:7d)"),
            ("dir:<path> / kind:<type>", "Filter Shell by directory or items by kind/len:>100"),
        ];
        let agent_rows = [
            ("Ctrl+B / Ctrl+⇧B", t.help_agent_desc(0)),
            ("Ctrl+T", t.cmd_promote_prompt()),
            ("Ctrl+R / Ctrl+⇧P", t.help_agent_desc(1)),
            ("Ctrl+A / Ctrl+E", t.help_agent_desc(2)),
            ("Ctrl+Shift+O / Ctrl+K", t.help_agent_desc(3)),
            ("Ctrl+/ · Ctrl+L · Ctrl+,", t.help_agent_desc(4)),
        ];
        let sections: [(&'static str, &str, &[(&str, &str)]); 3] = [
            (icons::COMPASS, t.help_sec_nav(), &nav_rows),
            (icons::FILTER, t.help_sec_search(), &search_rows),
            (icons::SPARKLE, t.help_sec_agent(), &agent_rows),
        ];

        div()
            .id("keybind-help-backdrop")
            .absolute()
            .inset_0()
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgba(0x000000B8))
            .on_click(cx.listener(|this, _, _, cx| {
                this.keybind_overlay_open = false;
                this.keybind_overlay_pinned = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("keybind-help-card")
                    .v_flex()
                    .w_full()
                    .max_w(px(920.0))
                    .max_h_full()
                    .overflow_hidden()
                    .p_4()
                    .gap_3()
                    .rounded_xl()
                    .bg(rgb(palette.background))
                    .border_1()
                    .border_color(rgb(palette.border))
                    .text_color(rgb(palette.foreground))
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child(icons::icon_glyph(
                                                icons::KEYBOARD,
                                                rgb(palette.accent),
                                            ))
                                            .child(t.help_title()),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.surface))
                                            .text_xs()
                                            .text_color(rgb(palette.accent))
                                            .child(t.help_hint()),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(if self.keybind_overlay_pinned {
                                        t.help_close_pinned()
                                    } else {
                                        t.help_close_release()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("keybind-help-scroll")
                            .track_scroll(&self.help_scroll)
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .v_flex()
                                    .w_full()
                                    .gap_3()
                                    // Highlighted context-aware section for current tab / edit mode
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w_full()
                                            .v_flex()
                                            .p_3()
                                            .gap_2()
                                            .rounded_lg()
                                            .bg(rgb(palette.surface))
                                            .border_1()
                                            .border_color(rgb(palette.accent))
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .min_w_0()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(palette.accent))
                                                    .child(icons::icon_glyph(
                                                        ctx_icon,
                                                        rgb(palette.accent),
                                                    ))
                                                    .child(ctx_title),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_flex()
                                                    .flex_wrap()
                                                    .gap_2()
                                                    .children(ctx_rows.into_iter().map(
                                                        |(key, desc)| {
                                                            div()
                                                                .max_w_full()
                                                                .h_flex()
                                                                .flex_wrap()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(palette.background))
                                                                .text_xs()
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .whitespace_nowrap()
                                                                        .px_1p5()
                                                                        .py_0p5()
                                                                        .rounded_sm()
                                                                        .bg(rgb(palette.surface))
                                                                        .border_1()
                                                                        .border_color(rgb(
                                                                            palette.border,
                                                                        ))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            palette.foreground,
                                                                        ))
                                                                        .child(key),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .min_w_0()
                                                                        .text_color(rgb(
                                                                            palette.muted,
                                                                        ))
                                                                        .child(desc),
                                                                )
                                                        },
                                                    )),
                                            ),
                                    )
                                    // Responsive structured reference columns
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w_full()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap_3()
                                            .children(sections.into_iter().map(
                                                |(sec_icon, title, rows)| {
                                                    div()
                                                        .v_flex()
                                                        .flex_1()
                                                        .min_w(px(320.0))
                                                        .max_w_full()
                                                        .overflow_hidden()
                                                        .p_3()
                                                        .gap_2()
                                                        .rounded_lg()
                                                        .bg(rgb(palette.surface))
                                                        .child(
                                                            div()
                                                                .h_flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .min_w_0()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(palette.accent))
                                                                .child(icons::icon_glyph(
                                                                    sec_icon,
                                                                    rgb(palette.accent),
                                                                ))
                                                                .child(title),
                                                        )
                                                        .children(rows.iter().map(|(key, desc)| {
                                                            div()
                                                                .w_full()
                                                                .h_flex()
                                                                .items_start()
                                                                .justify_between()
                                                                .gap_2()
                                                                .text_xs()
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .whitespace_nowrap()
                                                                        .px_1p5()
                                                                        .py_0p5()
                                                                        .rounded_sm()
                                                                        .bg(rgb(palette.background))
                                                                        .border_1()
                                                                        .border_color(rgb(
                                                                            palette.border,
                                                                        ))
                                                                        .text_color(rgb(
                                                                            palette.foreground,
                                                                        ))
                                                                        .child(*key),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .text_right()
                                                                        .text_color(rgb(
                                                                            palette.muted,
                                                                        ))
                                                                        .child(*desc),
                                                                )
                                                        }))
                                                },
                                            )),
                                    ),
                            ),
                    ),
            )
    }

    fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_lightbox.is_some() {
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
        } else if self.keybind_overlay_open {
            self.keybind_overlay_open = false;
            self.keybind_overlay_pinned = false;
            cx.notify();
        } else if self.settings_open {
            self.close_settings_discard_preview(window, cx);
        } else if self.search_help_open {
            self.search_help_open = false;
            cx.notify();
        } else if self.expanded_preview {
            self.expanded_preview = false;
            cx.notify();
        } else if !self.multi_selected.is_empty() {
            self.multi_selected.clear();
            cx.notify();
        } else if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.cancel_form(window, cx);
        } else if !self.query.trim().is_empty() {
            self.set_search_query_text(String::new(), window, cx);
        } else {
            self.close_popup(window, cx);
        }
    }

    fn undo_last_delete(&mut self, _: &UndoDelete, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.last_trashed_id {
            self.restore_trashed_item(id, cx);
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

    fn render_right_pane(
        &self,
        now: i64,
        selected_history_item: Option<&HistoryItem>,
        compact_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { editor, .. } => {
                let current_val = editor.read(cx).value().to_string();
                let line_count = current_val.lines().count().max(1);
                let char_count = current_val.chars().count();
                let editor_for_paste = editor.clone();
                let ed_trim = editor.clone();
                let ed_single = editor.clone();
                let ed_json = editor.clone();
                let ed_code = editor.clone();
                let ed_quote = editor.clone();
                div()
                    .key_context("KopipeImageEdit")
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
                                            .child(self.l10n().text_size(line_count, char_count)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child("Ctrl+Enter Paste · Ctrl+S Save & Paste · Ctrl+Shift+S File · Esc Cancel"),
                            ),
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
                                        action_button_with_icon(
                                            icons::CUT,
                                            "Trim",
                                            false,
                                            palette,
                                            "edit-tf-trim",
                                        )
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let v = ed_trim.read(cx).value().trim().to_string();
                                                ed_trim.update(cx, |s, cx| s.set_value(v, window, cx));
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::SINGLE_LINE,
                                            self.l10n().copy_single_line(),
                                            false,
                                            palette,
                                            "edit-tf-single",
                                        )
                                        .tooltip(make_tooltip(self.l10n().tip_join_single_line()))
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let v = ed_single
                                                    .read(cx)
                                                    .value()
                                                    .split_whitespace()
                                                    .collect::<Vec<_>>()
                                                    .join(" ");
                                                ed_single.update(cx, |s, cx| s.set_value(v, window, cx));
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::CODE_JSON,
                                            "Format JSON",
                                            false,
                                            palette,
                                            "edit-tf-json",
                                        )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = ed_json.read(cx).value().to_string();
                                                match kopipe_core::format_json_pretty(&raw) {
                                                    Ok(pretty) => {
                                                        ed_json.update(cx, |s, cx| s.set_value(pretty, window, cx));
                                                    }
                                                    Err(_) => this.show_toast("Not valid JSON", cx),
                                                }
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::CODE_TAGS,
                                            "Code Block",
                                            false,
                                            palette,
                                            "edit-tf-code",
                                        )
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let raw = ed_code.read(cx).value().to_string();
                                                let wrapped = format!("```\n{}\n```", raw.trim_end());
                                                ed_code.update(cx, |s, cx| s.set_value(wrapped, window, cx));
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::QUOTE,
                                            "Quote",
                                            false,
                                            palette,
                                            "edit-tf-quote",
                                        )
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let raw = ed_quote.read(cx).value().to_string();
                                                let quoted = raw
                                                    .lines()
                                                    .map(|l| format!("> {l}"))
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                ed_quote.update(cx, |s, cx| s.set_value(quoted, window, cx));
                                            })),
                                    ),
                            )
                            .child(
                                action_button_with_icon(
                                    icons::FILE_EDIT,
                                    "Open in $EDITOR (Ctrl+Shift+E)",
                                    false,
                                    palette,
                                    "edit-ext-editor",
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_in_external_editor(window, cx);
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(Textarea::new(editor).h_full()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                action_button_with_icon(
                                    icons::SAVE,
                                    "Save to File (Ctrl+Shift+S)",
                                    false,
                                    palette,
                                    "edit-save-file",
                                )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_current_to_file(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(
                                        action_button_with_icon(
                                            icons::CLOSE,
                                            self.l10n().cancel_btn(),
                                            false,
                                            palette,
                                            "edit-cancel",
                                        )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.cancel_form(window, cx);
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::SAVE,
                                            self.l10n().save_and_paste_btn(),
                                            false,
                                            palette,
                                            "edit-save-paste",
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_inline_text_edit(window, cx);
                                        }))
                                        .test_support(),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::PASTE,
                                            self.l10n().paste_edited_btn(),
                                            true,
                                            palette,
                                            "edit-paste",
                                        )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let text = editor_for_paste.read(cx).value().to_string();
                                                let write = backend::paste_text(
                                                    text,
                                                    PasteStrategy::Auto,
                                                    this.target_window.clone(),
                                                );
                                                this.finish_paste(write, window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::InlineImageEdit(state) => {
                let (disp_w, disp_h) = state.fitted_display_size(840.0, 440.0);
                let bounds_cell = state.canvas_bounds.clone();
                let preview_path = state.preview_path.clone();
                let active_tool = state.tool;
                let undo_count = state.ops.len();
                let active_fmt = state.export_format;
                let jpeg_quality = state.jpeg_quality;
                let resize_pct = state.resize_percent;
                let est_label = format_bytes(state.estimated_bytes);
                let dims_label = format!("{}x{} · {}% · ~{}", state.width, state.height, resize_pct, est_label);
                let drag_rect = state.current_drag_rect();
                let accent_u32 = palette.accent;
                let preview_path_str = preview_path.to_string_lossy().to_string();
                let preview_path_str_save = preview_path_str.clone();

                div()
                    .key_context("KopipeImageEdit")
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
                                                    let (bg, fg) = if is_active {
                                                        (rgb(palette.accent), rgb(palette.background))
                                                    } else {
                                                        (rgb(palette.background), rgb(palette.foreground))
                                                    };
                                                    let hover_bg = hex_alpha(palette.selection_bg, 0.55);
                                                    div()
                                                        .id(("img-tool", ti))
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_sm()
                                                        .bg(bg)
                                                        .when(!is_active, |el| el.hover(move |s| s.bg(hover_bg)))
                                                        .text_color(fg)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if let RightPaneMode::InlineImageEdit(st) =
                                                                &mut this.right_mode
                                                            {
                                                                st.tool = tool;
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(icons::icon_glyph(
                                                            icons::image_tool_icon(tool),
                                                            fg,
                                                        ))
                                                        .child(tool.label())
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_1()
                                            .child(
                                                action_button_with_icon(
                                                    icons::UNDO,
                                                    &format!("Undo ({undo_count})"),
                                                    false,
                                                    palette,
                                                    "img-undo",
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.undo();
                                                        cx.notify();
                                                    }
                                                })),
                                            )
                                            .child(
                                                action_button_with_icon(
                                                    icons::RESTORE,
                                                    "Reset",
                                                    false,
                                                    palette,
                                                    "img-reset",
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let RightPaneMode::InlineImageEdit(st) =
                                                        &mut this.right_mode
                                                    {
                                                        st.reset();
                                                        cx.notify();
                                                    }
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
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    let next = st.resize_percent.saturating_sub(10).max(10);
                                                    st.set_resize_percent(next);
                                                    cx.notify();
                                                }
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
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                            {
                                                st.set_resize_percent(pct);
                                                cx.notify();
                                            }
                                        }))
                                    }))
                                    .child(
                                        action_button("+10%", false, palette, "img-resize-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    let next = (st.resize_percent + 10).min(100);
                                                    st.set_resize_percent(next);
                                                    cx.notify();
                                                }
                                            })),
                                    )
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
                                        action_button_with_icon(
                                            icons::SAVE,
                                            &format!("Export {}", active_fmt.label()),
                                            false,
                                            palette,
                                            "img-export-fmt",
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let export_dir = this.config.ui.resolved_export_dir();
                                            if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                            {
                                                let fmt = st.export_format;
                                                match st.export_to_dir(&export_dir, fmt) {
                                                    Ok((p, sz)) => this.show_toast(
                                                        format!(
                                                            "Saved {} ({})",
                                                            p.file_name()
                                                                .and_then(|n| n.to_str())
                                                                .unwrap_or("image"),
                                                            format_bytes(sz as u64)
                                                        ),
                                                        cx,
                                                    ),
                                                    Err(e) => this.show_toast(
                                                        format!("Export failed: {e}"),
                                                        cx,
                                                    ),
                                                }
                                            }
                                        })),
                                    )
                                    .child(
                                        action_button("WebP", false, palette, "img-export-webp")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let export_dir = this.config.ui.resolved_export_dir();
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    match st
                                                        .export_to_dir(&export_dir, ImageExportFormat::Webp)
                                                    {
                                                        Ok((p, sz)) => this.show_toast(
                                                            format!(
                                                                "Saved {} ({})",
                                                                p.file_name()
                                                                    .and_then(|n| n.to_str())
                                                                    .unwrap_or("image.webp"),
                                                                format_bytes(sz as u64)
                                                            ),
                                                            cx,
                                                        ),
                                                        Err(e) => this.show_toast(
                                                            format!("Export failed: {e}"),
                                                            cx,
                                                        ),
                                                    }
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(rgb(palette.background))
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("img-edit-surface")
                                    .relative()
                                    .w(px(disp_w))
                                    .h(px(disp_h))
                                    .cursor_crosshair()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                            if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                                && let Some(pt) = st.normalized_point(ev.position)
                                            {
                                                st.drag_start = Some(pt);
                                                st.drag_current = Some(pt);
                                                cx.notify();
                                            }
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
                                            if let RightPaneMode::InlineImageEdit(st) =
                                                &mut this.right_mode
                                                && st.drag_start.is_some()
                                            {
                                                if let Some(pt) = st.normalized_point(ev.position) {
                                                    st.drag_current = Some(pt);
                                                }
                                                st.commit_drag(accent_u32);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(img(preview_path).size_full())
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                bounds_cell.set(bounds);
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .children(drag_rect.map(|r| {
                                        div()
                                            .absolute()
                                            .left(px(r.x * disp_w))
                                            .top(px(r.y * disp_h))
                                            .w(px(r.w * disp_w))
                                            .h(px(r.h * disp_h))
                                            .border_2()
                                            .border_color(rgb(palette.accent))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(palette.muted))
                                    .child(format!(
                                        "Drag to apply {} · {dims_label} · 1-4 Tools · Ctrl+Z Undo",
                                        active_tool.label()
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(
                                        action_button_with_icon(
                                            icons::SAVE,
                                            "Save to File",
                                            false,
                                            palette,
                                            "img-save-file",
                                        )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_current_to_file(cx);
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::CLOSE,
                                            "Cancel",
                                            false,
                                            palette,
                                            "img-cancel",
                                        )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.cancel_form(window, cx);
                                            })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::SAVE,
                                            "Save & Paste",
                                            false,
                                            palette,
                                            "img-save-paste",
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_image_file(
                                                preview_path_str_save.clone(),
                                                PasteStrategy::Auto,
                                                this.target_window.clone(),
                                                true,
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::PASTE,
                                            "Paste Edited",
                                            true,
                                            palette,
                                            "img-paste",
                                        )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let write = backend::paste_image_file(
                                                    preview_path_str.clone(),
                                                    PasteStrategy::Auto,
                                                    this.target_window.clone(),
                                                    false,
                                                );
                                                this.finish_paste(write, window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::SnippetVariableForm {
                snippet,
                placeholders,
                fields,
                fields_scroll,
                strategy,
                ..
            } => {
                let (icon, submit) = if *strategy == PasteStrategy::CopyOnly {
                    (icons::COPY, format!("{} (Enter)", t.copy_btn()))
                } else {
                    (icons::PASTE, t.paste_enter_btn().to_string())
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
                    expand_template(&snippet.body, &values, &self.builtin_context());
                div()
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
                                                    let (bg, fg) = if is_sel {
                                                        (rgb(palette.accent), rgb(palette.background))
                                                    } else {
                                                        (rgb(palette.background), rgb(palette.foreground))
                                                    };
                                                    div()
                                                        .id(("choice-opt", idx * 100 + opt_i))
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_md()
                                                        .text_xs()
                                                        .bg(bg)
                                                        .text_color(fg)
                                                        .cursor_pointer()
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
                                    .flex_1()
                                    .overflow_hidden()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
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
                                action_button(
                                    &format!("{} (Esc)", t.cancel_btn()), false, palette, "var-back",
                                )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_form(window, cx);
                                    })),
                            )
                            .child(
                                action_button_with_icon(icon, &submit, true, palette, "var-submit")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_snippet_form(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::NewHistoryForm { body_input, .. } => {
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
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.accent))
                                .child(icons::icon_glyph(icons::PLUS, rgb(palette.accent)))
                                .child(t.add_history_header()),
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
                .child(div().flex_1().min_h_0().child(Textarea::new(body_input).h_full()))
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .text_xs()
                        .child(
                            action_button_with_icon(
                                icons::CLOSE,
                                t.cancel_esc(),
                                false,
                                palette,
                                "new-hist-cancel",
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                })).test_support(),
                        )
                        .child(
                            action_button_with_icon(
                                icons::SAVE,
                                t.save_record(),
                                true,
                                palette,
                                "new-hist-save",
                            )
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
                .v_flex()
                .flex_1()
                .min_h_0()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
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
                            "Values are hidden here and stored as plain text on this device.",
                            "値は伏せ字で表示し、この端末に平文で保存します。",
                            "密钥值会隐藏显示，并以明文保存在此设备上。",
                            "값은 화면에서 가려지며 이 기기에 평문으로 저장됩니다.",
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
                            action_button_with_icon(
                                icons::CLOSE,
                                t.cancel_esc(),
                                false,
                                palette,
                                "new-sec-cancel",
                            )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                })),
                        )
                        .child(
                            action_button_with_icon(
                                icons::SAVE,
                                t.save_record(),
                                true,
                                palette,
                                "new-sec-save",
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
                ..
            } => div()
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
                                .text_color(rgb(palette.accent))
                                .child(icons::icon_glyph(icons::SNIPPET, rgb(palette.accent)))
                                .child(t.pick("New snippet", "新しいスニペット", "新建片段", "새 스니펫")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(t.pick("Ctrl+S Save", "Ctrl+S 保存", "Ctrl+S 保存", "Ctrl+S 저장")),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(div().w(px(140.0)).child(Input::new(folder_input)))
                        .child(div().flex_1().child(Input::new(title_input))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(Textarea::new(body_input).h_full()),
                )
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .text_xs()
                        .child(
                            action_button_with_icon(
                                icons::CLOSE,
                                t.cancel_esc(),
                                false,
                                palette,
                                "new-snip-cancel",
                            ).test_support().on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.cancel_form(window, cx);
                                }),
                            ),
                        )
                        .child(
                            action_button_with_icon(
                                icons::SAVE,
                                t.save_record(),
                                true,
                                palette,
                                "new-snip-save",
                            ).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.save_new_snippet_form(window, cx);
                                }),
                            ),
                        ),
                )
                .into_any_element(),
            RightPaneMode::Preview => {
                if self.category == CategoryTab::Snippets {
                    let visible = self.visible_snippets();
                    let idx = self.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(snip) = visible.get(idx).copied() else {
                        return render_empty_state(
                            icons::SNIPPET,
                            self.l10n().empty_snippets(),
                            false,
                            palette,
                        );
                    };
                    let folder = self.folder_name_for(snip.folder_id).to_string();
                    let vars = extract_custom_placeholders(&snip.body);
                    let preview =
                        expand_template(&snip.body, &BTreeMap::new(), &self.builtin_context());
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
                                        .gap_1()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(icons::icon_glyph(
                                            icons::FOLDER,
                                            rgb(palette.muted),
                                        ))
                                        .child(format!("{folder} · {}", self.l10n().use_count(snip.use_count))),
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
                                .flex_1()
                                .min_h_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .text_sm()
                                .child(snip.body.clone()),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(t.pick("Expanded preview", "展開プレビュー", "展开预览", "확장 미리보기")),
                                )
                                .child(
                                    div()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .text_xs()
                                        .text_color(rgb(palette.foreground))
                                        .child(preview),
                                ),
                        )
                        .into_any_element();
                }

                if self.category == CategoryTab::Files {
                    let visible = self.visible_recent_files();
                    let idx = self.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(file) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.files_loaded {
                            (icons::SYNC, t.loading_files(), true)
                        } else {
                            (icons::FOLDER, t.empty_files(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let uri_for_paste = file.file_uri.clone();
                    let path_for_copy = file.path.to_string_lossy().to_string();
                    let path_display = path_for_copy.clone();
                    let (f_icon, f_icon_color) = icons::file_icon(&file.file_name, file.is_image);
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
                                    .flex_1()
                                    .min_h_0()
                                    .items_center()
                                    .justify_center()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .child(
                                        img(file.path.clone())
                                            .max_w_full()
                                            .max_h(px(300.0))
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
                                            "Modified {}",
                                            self.l10n().relative_time(now, file.modified_ms)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    action_button_with_icon(
                                        icons::COPY,
                                        "Copy Path (Shift+Enter)",
                                        false,
                                        palette,
                                        "file-copy-path",
                                    )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_text(
                                                path_for_copy.clone(),
                                                PasteStrategy::CopyOnly,
                                                this.target_window.clone(),
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                )
                                .child(
                                    action_button_with_icon(
                                        icons::PASTE,
                                        "Paste File (Enter)",
                                        true,
                                        palette,
                                        "file-paste-uri",
                                    )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_file_uri(
                                                uri_for_paste.clone(),
                                                PasteStrategy::Auto,
                                                this.target_window.clone(),
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                ),
                        )
                        .into_any_element();
                }

                if self.category == CategoryTab::Timeline {
                    let visible = self.visible_timeline();
                    let idx = self.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(entry) = visible.get(idx).cloned() else {
                        return render_empty_state(
                            icons::HISTORY,
                            self.l10n().empty_timeline(),
                            false,
                            palette,
                        );
                    };
                    let (badge_icon, badge, badge_color) = match entry.source {
                        TimelineSource::Clipboard => (icons::CLIPBOARD, "CLIPBOARD", rgb(palette.accent)),
                        TimelineSource::Shell => (icons::TERMINAL, "SHELL", rgb(0x34D399)),
                    };
                    let paste_text_val = entry.text.clone();
                    let copy_text_val = entry.text.clone();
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
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .text_sm()
                                .overflow_hidden()
                                .child(entry.text),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    action_button_with_icon(
                                        icons::COPY,
                                        self.l10n().copy_btn(),
                                        false,
                                        palette,
                                        "timeline-copy",
                                    )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_text(
                                                copy_text_val.clone(),
                                                PasteStrategy::CopyOnly,
                                                this.target_window.clone(),
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                )
                                .child(
                                    action_button_with_icon(
                                        icons::PASTE,
                                        self.l10n().paste_enter_btn(),
                                        true,
                                        palette,
                                        "timeline-paste",
                                    )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::paste_text(
                                                paste_text_val.clone(),
                                                PasteStrategy::Auto,
                                                this.target_window.clone(),
                                            );
                                            this.finish_paste(write, window, cx);
                                        })),
                                ),
                        )
                        .into_any_element();
                }

                if self.category == CategoryTab::Secrets {
                    let visible = self.visible_secrets();
                    let idx = self.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(sec) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.secrets_loaded {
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
                                    "Enter pastes the full value. Shift+Enter copies it to the clipboard. Values are stored locally in plain text.",
                                    "Enter で値を貼り付け、Shift+Enter でクリップボードにコピーします。値はこの端末に平文で保存されます。",
                                    "Enter 粘贴完整密钥值。Shift+Enter 将其复制到剪贴板。密钥值在本机以明文保存。",
                                    "Enter로 전체 값을 붙여넣고 Shift+Enter로 복사합니다. 값은 이 기기에 평문으로 저장됩니다.",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    div()
                                        .id("secret-paste-btn")
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.accent))
                                        .text_color(rgb(palette.background))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::copy_secret(
                                                sec_id,
                                                PasteStrategy::Auto,
                                                this.target_window.clone(),
                                            );
                                            this.finish_paste(write, window, cx);
                                        }))
                                        .child(icons::icon_glyph(
                                            icons::PASTE,
                                            rgb(palette.background),
                                        ))
                                        .child(t.pick("Paste secret", "値を貼り付け", "粘贴密钥", "시크릿 붙여넣기")),
                                )
                                .child(
                                    div()
                                        .id("secret-copy-btn")
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .border_1()
                                        .border_color(rgb(palette.border))
                                        .text_color(rgb(palette.foreground))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let write = backend::copy_secret(
                                                sec_id,
                                                PasteStrategy::CopyOnly,
                                                this.target_window.clone(),
                                            );
                                            this.finish_paste(write, window, cx);
                                        }))
                                        .child(icons::icon_glyph(
                                            icons::COPY,
                                            rgb(palette.foreground),
                                        ))
                                        .child(t.pick("Copy only", "値をコピー", "复制密钥", "시크릿 복사")),
                                )
                                .child(
                                    div()
                                        .id("secret-reveal-btn")
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .border_1()
                                        .border_color(rgb(palette.border))
                                        .text_color(rgb(palette.accent))
                                        .text_xs()
                                        .cursor_pointer()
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
                                        }))
                                        .child(icons::icon_glyph(
                                            if revealed_val.is_some() {
                                                icons::EYE_OFF
                                            } else {
                                                icons::EYE
                                            },
                                            rgb(palette.accent),
                                        ))
                                        .child(if revealed_val.is_some() {
                                            t.pick("Hide", "隠す", "隐藏", "숨기기")
                                        } else {
                                            t.pick("Reveal (3s)", "3秒表示", "显示 3 秒", "3초간 보기")
                                        }),
                                )
                                .child(
                                    div()
                                        .id("secret-copy-masked-btn")
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.background))
                                        .border_1()
                                        .border_color(rgb(palette.border))
                                        .text_color(rgb(palette.muted))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let write = backend::paste_text(
                                                masked_for_copy.clone(),
                                                PasteStrategy::CopyOnly,
                                                this.target_window.clone(),
                                            );
                                            this.show_copy_result(write, t.pick("Copied masked preview", "伏せ字でコピーしました", "已复制掩码", "가려진 값을 복사했습니다"), cx);
                                        }))
                                        .child(icons::icon_glyph(
                                            icons::SHIELD_OUTLINE,
                                            rgb(palette.muted),
                                        ))
                                        .child(t.pick("Copy masked", "伏せ字でコピー", "复制掩码", "가려진 값 복사")),
                                ),
                        )
                        .into_any_element();
                }

                if self.category == CategoryTab::Shell {
                    let visible = self.visible_shell_history();
                    let idx = self.selected_idx.min(visible.len().saturating_sub(1));
                    let Some(entry) = visible.get(idx).copied().cloned() else {
                        let t = self.l10n();
                        let (icon, msg, loading) = if !self.shell_loaded {
                            (icons::SYNC, t.loading_shell(), true)
                        } else {
                            (icons::TERMINAL, t.empty_shell(), false)
                        };
                        return render_empty_state(icon, msg, loading, palette);
                    };
                    let cmd_for_copy = entry.command.clone();
                    let cmd_for_paste = entry.command.clone();
                    let cmd_for_snip = entry.command.clone();
                    let title_for_snip: String = entry.command.chars().take(36).collect();
                    let when_label = entry
                        .timestamp_ms
                        .map(|ts| self.l10n().relative_time(now, ts))
                        .unwrap_or_else(|| "unknown time".to_string());
                    let meta = format!("{} · {}x · {}", entry.shell, entry.frequency, when_label);
                    let entry_cwd = entry.cwd.clone();
                    let has_any_cwd = self.shell_history.iter().any(|e| e.cwd.is_some());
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
                                        .child(format!("Shell Command ({})", entry.shell)),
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
                                        div()
                                            .id("shell-filter-cwd-btn")
                                            .flex_shrink_0()
                                            .h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.surface))
                                            .border_1()
                                            .border_color(rgb(palette.border))
                                            .text_xs()
                                            .text_color(rgb(palette.accent))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_shell_dir_filter(
                                                    Some(&dir_for_click),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(icons::icon_glyph(
                                                icons::FILTER,
                                                rgb(palette.accent),
                                            ))
                                            .child("Filter dir"),
                                    ),
                            )
                        })
                        .when(!has_any_cwd, |el| {
                            el.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(palette.background))
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child("Tip: Add `eval \"$(kopipe shell-init zsh)\"` (or bash/fish) to record working directories."),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .p_2p5()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .overflow_hidden()
                                .text_sm()
                                .text_color(rgb(palette.foreground))
                                .child(highlight::styled_code_or_search_element(
                                    entry.command,
                                    true,
                                    &self.query,
                                    palette,
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap_2()
                                .text_xs()
                                .child(
                                    action_button_with_icon(
                                        icons::SNIPPET,
                                        "Save as Snippet",
                                        false,
                                        palette,
                                        "shell-save-snippet",
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_new_snippet_prefilled(
                                            this.category,
                                            "Shell",
                                            &title_for_snip,
                                            &cmd_for_snip,
                                            window,
                                            cx,
                                        );
                                    })),
                                )
                                .child(
                                    action_button_with_icon(
                                        icons::COPY,
                                        "Copy Only (Shift+Enter)",
                                        false,
                                        palette,
                                        "shell-copy-only",
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let write = backend::paste_text(
                                            cmd_for_copy.clone(),
                                            PasteStrategy::CopyOnly,
                                            this.target_window.clone(),
                                        );
                                        this.finish_paste(write, window, cx);
                                    })),
                                )
                                .child(
                                    action_button_with_icon(
                                        icons::PASTE,
                                        "Paste Command (Enter)",
                                        true,
                                        palette,
                                        "shell-paste-cmd",
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let write = backend::paste_text(
                                            cmd_for_paste.clone(),
                                            PasteStrategy::Auto,
                                            this.target_window.clone(),
                                        );
                                        this.finish_paste(write, window, cx);
                                    })),
                                ),
                        )
                        .into_any_element();
                }

                let Some(item) = selected_history_item else {
                    return div().flex_1().into_any_element();
                };
                let img_path = if item.kind == ContentKind::Image {
                    item.blob_hash
                        .as_deref()
                        .map(|h| self.blob_path_for(h))
                        .filter(|p| p.exists())
                } else {
                    None
                };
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
                                        let source = item.source_app.as_deref().unwrap_or_default();
                                        if compact_preview {
                                            source.to_owned()
                                        } else {
                                            format!("{source} · {} · {}", self.l10n().use_count(item.use_count), format_bytes(item.byte_size))
                                        }
                                    }),
                            )
                            .when(self.category.is_active_history(), |el| {
                                el.child(self.move_to_trash_button(item.id, cx))
                            }),
                    )
                    .when(self.category == CategoryTab::Trash, |el| {
                        el.child(self.trash_buttons(item.id, cx))
                    })
                    .children(parsed_color.clone().map(|base_color| {
                        let (dh, ds, dl) = self.color_adjust;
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
                                                            .child("Adjust HSL or click any format to paste"),
                                                    ),
                                            ),
                                    )
                                    .when(adjusted, |el| {
                                        el.child(
                                            action_button_with_icon(
                                                icons::RESTORE,
                                                "Reset",
                                                false,
                                                palette,
                                                "color-reset",
                                            )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.color_adjust = (0.0, 0.0, 0.0);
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
                                                this.color_adjust.0 -= 15.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("H +15°", false, palette, "clr-h-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.color_adjust.0 += 15.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("S -10%", false, palette, "clr-s-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.color_adjust.1 -= 10.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("S +10%", false, palette, "clr-s-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.color_adjust.1 += 10.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("L -8%", false, palette, "clr-l-minus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.color_adjust.2 -= 8.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        action_button("L +8%", false, palette, "clr-l-plus")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.color_adjust.2 += 8.0;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .children(ColorFormat::ALL.iter().copied().enumerate().map(|(fi, fmt)| {
                                let formatted = color.format_as(fmt);
                                let paste_val = formatted.clone();
                                div()
                                    .id(("color-fmt-row", fi))
                                    .h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(palette.surface))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let write = backend::paste_text(
                                            paste_val.clone(),
                                            PasteStrategy::Auto,
                                            this.target_window.clone(),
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
                        let lightbox_path = path.clone();
                        let img_item_id = item.id;
                        let existing_ocr = item
                            .text_content
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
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
                                    "Sensitive content detected in screenshot: {}",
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
                                                "Blur / Mosaic",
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
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip("Click or Ctrl+R to zoom image"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.image_lightbox = Some(lightbox_path.clone());
                                        cx.notify();
                                    }))
                                    .child(
                                        img(path)
                                            .max_w_full()
                                            .max_h(px(300.0))
                                            .object_fit(ObjectFit::Contain),
                                    ),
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
                                                        .child(format!("OCR ({ocr_len} chars)")),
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
                                                                        this.target_window.clone(),
                                                                    );
                                                                    this.show_copy_result(
                                                                        write,
                                                                        format!("Copied OCR text ({n} chars)"),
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
                                                                        this.target_window.clone(),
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
                                            let target = this.target_window.clone();
                                            this.show_toast("Running OCR...", cx);
                                            cx.spawn(async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move { backend::ocr_image_file(&p) })
                                                    .await;
                                                let _ = this.update(cx, |this, cx| match res {
                                                    Ok(text) if !text.is_empty() => {
                                                        let n = text.chars().count();
                                                        backend::save_image_ocr_text(
                                                            img_item_id,
                                                            text.clone(),
                                                        );
                                                        this.patch_history_item(
                                                            img_item_id,
                                                            |item| item.text_content = Some(text.clone()),
                                                            cx,
                                                        );
                                                        let write = backend::paste_text(
                                                            text,
                                                            PasteStrategy::CopyOnly,
                                                            target,
                                                        );
                                                        this.show_copy_result(
                                                            write,
                                                            format!("OCR indexed & copied {n} chars"),
                                                            cx,
                                                        );
                                                    }
                                                    Ok(_) => this.show_toast(
                                                        "OCR found no text",
                                                        cx,
                                                    ),
                                                    Err(err) => this.show_toast(
                                                        format!("OCR error: {err}"),
                                                        cx,
                                                    ),
                                                });
                                            })
                                            .detach();
                                        })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::SAVE,
                                            "Save to File",
                                            false,
                                            palette,
                                            "preview-img-save-file",
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_current_to_file(cx);
                                        })),
                                    )
                                    .child(
                                        action_button_with_icon(
                                            icons::PENCIL,
                                            self.l10n().edit_image_btn(),
                                            false,
                                            palette,
                                            "open-img-edit",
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
                        let is_url = item.kind == ContentKind::Url;
                        let url_to_open = if is_url {
                            item.text_content.as_deref().unwrap_or_default().trim().to_owned()
                        } else {
                            String::new()
                        };
                        let url_meta = self.url_meta_cache.get(&url_to_open).and_then(Clone::clone);
                        let info_url = url_to_open.clone();
                        let quick_action = |icon, label: &'static str, id| {
                            let caption = if compact_preview { "" } else { label };
                            action_button_with_icon(icon, caption, false, palette, id)
                                .when(compact_preview, |el| el.px_1p5().tooltip(make_tooltip(label)))
                        };
                        el.when_some(url_meta, |el, meta| {
                            el.child(
                                div()
                                    .v_flex()
                                    .gap_0p5()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .when_some(meta.title, |el, title| {
                                        el.child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.accent))
                                                .child(title),
                                        )
                                    })
                                    .when_some(meta.description, |el, desc| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(desc.chars().take(180).collect::<String>()),
                                        )
                                    }),
                            )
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
                                .border_1()
                                .border_color(rgb(palette.border))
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
                                        .when(is_url && !self.url_meta_cache.contains_key(&info_url), |el| {
                                            el.child(
                                                quick_action(
                                                    icons::LINK,
                                                    self.l10n().pick("Fetch page info", "ページ情報を取得", "获取网页信息", "페이지 정보 가져오기"),
                                                    "fetch-url-info",
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ensure_url_metadata_loaded(&info_url, cx);
                                                })),
                                            )
                                        })
                                        .when(is_url, |el| {
                                            el.child(
                                                quick_action(icons::OPEN_EXTERNAL, self.l10n().open_url_btn(), "quick-open-url")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    backend::open_url(&url_to_open);
                                                    this.show_toast("Opened URL in browser", cx);
                                                })),
                                            )
                                        })
                                        .child(
                                            quick_action(icons::READER, self.l10n().reader_btn(), "quick-reader-view")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_reader_view(window, cx);
                                            })),
                                        )
                                        .child(
                                            quick_action(icons::SAVE, self.l10n().save_file(), "quick-save-file")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_current_to_file(cx);
                                            })),
                                        )
                                        .when(line_count > 1, |el| {
                                            el.child(
                                                quick_action(icons::SINGLE_LINE, self.l10n().copy_single_line(), "quick-single-line")
                                                .when(!compact_preview, |el| {
                                                    el.tooltip(make_tooltip(self.l10n().tip_join_single_line()))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let Some(text) = this.history_action_text(item_id) else { return };
                                                    let single_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
                                                    let write = backend::paste_text(
                                                        single_line,
                                                        PasteStrategy::CopyOnly,
                                                        this.target_window.clone(),
                                                    );
                                                    this.show_copy_result(write, "Copied as single line", cx);
                                                })),
                                            )
                                        })
                                        .when(
                                            kopipe_core::is_agent_prompt_or_response(
                                                item.source_app.as_deref(),
                                            ),
                                            |el| {
                                                el.child(
                                                    quick_action(icons::SPARKLE, self.l10n().promote_template(), "quick-promote-prompt")
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.promote_prompt_action(
                                                                &PromotePrompt,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            },
                                        )
                                        .child(
                                            quick_action(icons::PACKAGE, self.l10n().bundle_btn(), "quick-bundle-agent")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_bundle_action(
                                                    &CreateBundle,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            quick_action(icons::SNIPPET, self.l10n().pick("Snippet", "スニペット", "片段", "스니펫"), "quick-to-snippet")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let Some(text) = this.history_action_text(item_id) else { return };
                                                let snip_body = text.into_owned();
                                                let snip_title: String = snip_body.lines().next()
                                                    .unwrap_or("Snippet").trim().chars().take(36).collect();
                                                this.open_new_snippet_prefilled(
                                                    this.category,
                                                    "General",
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
                    .when(!compact_preview, |el| el.child({
                        let app_name = item
                            .source_app
                            .clone()
                            .unwrap_or_else(|| "unknown".to_string());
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
        if let Some(prompt) = &self.pending_discard {
            return self.render_discard(prompt, cx);
        }
        if let Some(prompt) = &self.pending_purge {
            return self.render_purge(prompt, cx);
        }
        if let Some(bundles) = &self.bundle_view {
            return div()
                .size_full()
                .font(Font {
                    family: self.ui_font.clone(),
                    fallbacks: Some(self.ui_font_fallbacks.clone()),
                    ..Font::default()
                })
                .child(bundles.clone());
        }
        self.refresh_history_search(cx);
        self.history_selection_lost = false;
        let rows = self.visible_rows();
        let visible_len = rows.len();
        let selected_idx = self.selected_idx.min(visible_len.saturating_sub(1));
        let palette = self.palette.clone();
        let now = now_ms();

        let status_badge = match self.daemon_status {
            DaemonStatus::Live => rgb(palette.accent),
            DaemonStatus::Paused | DaemonStatus::Offline => rgb(palette.muted),
            DaemonStatus::Failed(_) => rgb(0xF59E0B),
        };

        let t = self.l10n();
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let width_rem = width / self.preview_font_size;
        let compact_toolbar = width_rem < 58.;
        let tight_toolbar = width_rem < 50.;
        let compact_preview = tight_toolbar || f32::from(viewport.height) < self.preview_font_size * 30.;
        let hover_row_bg = hex_alpha(palette.selection_bg, 0.42);
        let hover_btn_bg = hex_alpha(palette.selection_bg, 0.60);
        let target_app = self
            .target_window
            .as_ref()
            .map(|w| w.app_class.as_str())
            .filter(|s| !s.is_empty());
        let scope_label = self.scope.label_l10n(target_app, t, compact_toolbar);
        let history_idx = match &rows {
            ListRows::History(indices) => indices.get(selected_idx).copied(),
            _ => None,
        };
        let batch_active = self.multi_selected.len() > 1 && matches!(self.right_mode, RightPaneMode::Preview);
        let batch = batch_active.then(|| self.batch_preview(&rows));
        let can_paste_batch = matches!(batch, Some(selection::BatchPreview::Text { .. }));
        let right_pane_content = if let Some(preview) = batch {
            self.render_batch_preview(preview)
        } else {
            self.prepare_text_preview(history_idx);
            let selected = history_idx.map(|i| &self.active_history_slice()[i]);
            self.render_right_pane(now, selected, compact_preview, cx)
        };

        let is_reversed = self.layout_direction.is_reversed();
        let use_virtual_list = visible_len > history::STATIC_ROWS;
        let show_dates = visible_len > 1 && match &rows {
            ListRows::History(indices) => {
                let source = self.active_history_slice();
                let first = date_bucket(now, source[indices[0]].last_used_at_ms);
                indices.iter().skip(1).any(|&i| date_bucket(now, source[i].last_used_at_ms) != first)
            }
            ListRows::Timeline(entries) => {
                let first = date_bucket(now, entries[0].timestamp_ms);
                entries.iter().skip(1).any(|e| date_bucket(now, e.timestamp_ms) != first)
            }
            _ => false,
        };
        let render_row = move |this: &Self, idx: usize, cx: &Context<Self>| {
            let palette = &this.palette;
            let is_selected = idx == selected_idx || this.multi_selected.contains(&idx);
            let row_bg = if is_selected { this.selection_alpha() } else { this.row_idle_alpha() };
            let row_fg = rgb(if is_selected { palette.selection_fg } else { palette.foreground });
            match &rows {
                ListRows::Snippets(indices) => {
                    let Some(snip) = this.snippets.snippets.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let folder = this.folder_name_for(snip.folder_id).to_string();
                    let num_prefix = if idx < 9 {
                        format!("{}. ", idx + 1)
                    } else {
                        String::new()
                    };
                    let body_preview: String = snip
                        .body
                        .replace(['\n', '\r', '\t'], " ")
                        .chars()
                        .take(36)
                        .collect();
                    let snip_title_el = if !is_selected && !this.query.trim().is_empty() {
                        highlight::highlighted_text_element(
                            format!("{num_prefix}{}", snip.title),
                            &this.query,
                            palette,
                        )
                    } else {
                        format!("{num_prefix}{}", snip.title).into_any_element()
                    };
                    div()
                        .id(("snip-row", idx))
                        .test_support()
                        .v_flex()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.selected_idx == idx {
                                this.activate_index(idx, PasteStrategy::Auto, window, cx);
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
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .overflow_hidden()
                                        .child(icons::icon_glyph(
                                            icons::SNIPPET,
                                            rgb(palette.accent),
                                        ))
                                        .child(snip_title_el),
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
                                        .child(folder),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child(body_preview),
                        )
                        .into_any_element()
                }
                ListRows::Files(indices) => {
                    let Some(file) = this.recent_files.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let num_prefix = if idx < 9 {
                        format!("{}. ", idx + 1)
                    } else {
                        String::new()
                    };
                    let short_name: String = file.file_name.chars().take(34).collect();
                    let meta = format!(
                        "{} · {} · {}",
                        file.folder_label,
                        format_bytes(file.byte_size),
                        this.l10n().relative_time(now, file.modified_ms),
                    );
                    let (f_icon, f_icon_color) = icons::file_icon(&file.file_name, file.is_image);
                    let file_thumb = (file.is_image && file.path.exists()).then(|| file.path.clone());
                    let ext_badge = file
                        .file_name
                        .rsplit('.')
                        .next()
                        .filter(|e| *e != file.file_name && e.len() <= 5)
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| if file.is_image { "IMG" } else { "FILE" }.to_string());
                    let file_name_el = if !is_selected && !this.query.trim().is_empty() {
                        highlight::highlighted_text_element(
                            format!("{num_prefix}{short_name}"),
                            &this.query,
                            palette,
                        )
                    } else {
                        format!("{num_prefix}{short_name}").into_any_element()
                    };
                    div()
                        .id(("file-row", idx))
                        .test_support()
                        .v_flex()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.selected_idx == idx {
                                this.activate_index(idx, PasteStrategy::Auto, window, cx);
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
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .overflow_hidden()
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
                                        .child(file_name_el),
                                )
                                .child(
                                    div()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(rgb(palette.background))
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(ext_badge),
                                ),
                        )
                        .child(div().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::Timeline(timeline) => {
                    let entry = &timeline[idx];
                    let bucket = date_bucket(now, entry.timestamp_ms);
                    let sep_label = if show_dates {
                        let neighbor_bucket = if is_reversed {
                            (idx + 1 < visible_len)
                                .then(|| date_bucket(now, timeline[idx + 1].timestamp_ms))
                        } else {
                            (idx > 0).then(|| date_bucket(now, timeline[idx - 1].timestamp_ms))
                        };
                        (neighbor_bucket != Some(bucket)).then(|| date_bucket_label(bucket, t))
                    } else {
                        None
                    };
                    let (badge_icon, badge, badge_color) = match entry.source {
                        TimelineSource::Clipboard => (icons::CLIPBOARD, "CLIP", rgb(palette.accent)),
                        TimelineSource::Shell => (icons::TERMINAL, "SHELL", rgb(0x34D399)),
                    };
                    let preview = {
                        let line = entry.text.lines().next().unwrap_or("").trim();
                        let mut s: String = line.chars().take(52).collect();
                        if line.chars().count() > 52 {
                            s.push_str("...");
                        }
                        s
                    };
                    let preview_el = if !is_selected && !this.query.trim().is_empty() {
                        highlight::highlighted_text_element(preview, &this.query, palette)
                    } else {
                        preview.into_any_element()
                    };
                    let meta = format!(
                        "{} · {}",
                        entry.origin,
                        this.l10n().relative_time(now, entry.timestamp_ms)
                    );
                    div()
                        .id(("timeline-row", idx))
                        .flex_shrink_0()
                        .v_flex()
                        .gap_1()
                        .when_some(sep_label, |el, label| {
                            el.child(render_date_separator(label, palette))
                        })
                        .child(
                            div()
                                .id(("timeline-row-body", idx))
                                .test_support()
                                .v_flex()
                                .gap_1()
                                .px_2p5()
                                .py_2()
                                .rounded_md()
                                .bg(row_bg)
                                .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                                .border_l_2()
                                .border_color(if is_selected {
                                    rgb(palette.accent)
                                } else {
                                    transparent_black().into()
                                })
                                .text_color(row_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                    if ev.click_count() >= 2 {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
                                    } else {
                                        this.selected_idx = idx;
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_sm()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(rgb(palette.background))
                                                .text_xs()
                                                .text_color(badge_color)
                                                .child(icons::icon_glyph(badge_icon, badge_color))
                                                .child(badge),
                                        )
                                        .child(div().flex_1().overflow_hidden().child(preview_el)),
                                )
                                .child(div().text_xs().text_color(rgb(palette.muted)).child(meta)),
                        )
                        .into_any_element()
                }
                ListRows::Secrets(indices) => {
                    let Some(sec) = this.secrets.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let num_prefix = if idx < 9 {
                        format!("{}. ", idx + 1)
                    } else {
                        String::new()
                    };
                    let detector = if sec.detector == "manual" {
                        t.pick("Manual", "手動", "手动", "직접 추가")
                    } else {
                        &sec.detector
                    };
                    let meta = format!("{detector} · {}", sec.masked_preview);
                    let sec_label_el = if !is_selected && !this.query.trim().is_empty() {
                        highlight::highlighted_text_element(
                            format!("{num_prefix}{}", sec.label),
                            &this.query,
                            palette,
                        )
                    } else {
                        format!("{num_prefix}{}", sec.label).into_any_element()
                    };
                    div()
                        .id(("secret-row", idx))
                        .test_support()
                        .flex_shrink_0()
                        .v_flex()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.selected_idx == idx {
                                this.activate_index(idx, PasteStrategy::Auto, window, cx);
                            } else {
                                this.selected_idx = idx;
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .overflow_hidden()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(icons::icon_glyph(
                                            icons::KEY,
                                            rgb(palette.accent),
                                        ))
                                        .child(sec_label_el),
                                )
                                .when(sec.pinned, |el| {
                                    el.child(pin_icon(rgb(palette.accent)))
                                }),
                        )
                        .child(div().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::Shell(indices) => {
                    let Some(entry) = this.shell_history.get(indices[idx]) else {
                        return div().into_any_element();
                    };
                    let num_prefix = if idx < 9 {
                        format!("{}. ", idx + 1)
                    } else {
                        String::new()
                    };
                    let single_line = entry.command.replace(['\n', '\r', '\t'], " ");
                    let trimmed = single_line.trim();
                    let mut short_cmd: String = trimmed.chars().take(36).collect();
                    if trimmed.chars().count() > 36 {
                        short_cmd.push_str("...");
                    }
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
                    let cmd_el = if !is_selected && !this.query.trim().is_empty() {
                        highlight::highlighted_text_element(
                            format!("{num_prefix}{short_cmd}"),
                            &this.query,
                            palette,
                        )
                    } else {
                        format!("{num_prefix}{short_cmd}").into_any_element()
                    };
                    div()
                        .id(("shell-row", idx))
                        .test_support()
                        .flex_shrink_0()
                        .v_flex()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(row_bg)
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                        .text_color(row_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.selected_idx == idx {
                                this.activate_index(idx, PasteStrategy::Auto, window, cx);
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
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_1()
                                        .overflow_hidden()
                                        .child(icons::icon_glyph(
                                            icons::TERMINAL,
                                            rgb(0x34D399),
                                        ))
                                        .child(cmd_el),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(entry.shell.clone()),
                                ),
                        )
                        .child(div().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                }
                ListRows::History(history_indices) => {
                    let source = this.active_history_slice();
                    let Some(item) = source.get(history_indices[idx]) else {
                        return div().into_any_element();
                    };
                    let bucket = date_bucket(now, item.last_used_at_ms);
                    let sep_label = if show_dates {
                        let neighbor_bucket = if is_reversed {
                            (idx + 1 < visible_len).then(|| {
                                date_bucket(now, source[history_indices[idx + 1]].last_used_at_ms)
                            })
                        } else {
                            (idx > 0).then(|| {
                                date_bucket(now, source[history_indices[idx - 1]].last_used_at_ms)
                            })
                        };
                        (neighbor_bucket != Some(bucket)).then(|| date_bucket_label(bucket, t))
                    } else {
                        None
                    };
                    let title = this.history_row_title(item);
                    let title_el = if !this.query.trim().is_empty() {
                        highlight::styled_text_with_romaji(
                            title, false, &this.query, palette, this.config.features.romaji_search,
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
                        (icons::SPARKLE, rgb(0xA78BFA))
                    } else {
                        (
                            icons::content_kind_icon(item.kind),
                            icons::content_kind_color(item.kind, palette),
                        )
                    };
                    let item_id = item.id;
                    let meta = history::row_metadata(item, now, t);
                    div()
                        .id(("history-row", idx))
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_1()
                        .when_some(sep_label, |el, label| {
                            el.child(render_date_separator(label, palette))
                        })
                        .child(
                            div()
                                .id(("history-row-body", idx))
                                .test_support()
                                .w_full()
                                .min_w_0()
                                .v_flex()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(row_bg)
                                .when(!is_selected, |el| el.hover(move |s| s.bg(hover_row_bg)))
                                .border_l_2()
                                .border_color(if is_selected {
                                    rgb(palette.accent)
                                } else {
                                    rgb(palette.surface)
                                })
                                .text_color(row_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let Some(idx) = this.visible_history().iter().position(|row| row.id == item_id) else {
                                        return;
                                    };
                                    this.anchor_history_cursor();
                                    this.multi_selected.clear();
                                    if this.selected_idx == idx {
                                        this.activate_index(idx, PasteStrategy::Auto, window, cx);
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
                                                .h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .children(color_dot.map(|hex| {
                                                    div()
                                                        .flex_shrink_0()
                                                        .w(px(12.0))
                                                        .h(px(12.0))
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(rgb(palette.border))
                                                        .bg(rgb(hex))
                                                }))
                                                .children(thumb_path.clone().map(|p| {
                                                    div()
                                                        .flex_shrink_0()
                                                        .w(px(32.0))
                                                        .h(px(22.0))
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
                                                                .w(px(20.0))
                                                                .h(px(20.0))
                                                                .rounded_sm()
                                                                .bg(rgb(palette.background))
                                                                .text_color(kind_color)
                                                                .text_xs()
                                                                .child(kind_icon),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .when(item.kind == ContentKind::Url, |el| el.text_ellipsis_middle())
                                                        .child(title_el),
                                                ),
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
                                                .when_some(this.selection_number(idx), |el, order| {
                                                    el.child(div().text_xs().text_color(rgb(palette.accent)).child(format!("#{order}")))
                                                })
                                                .when(idx < 9 && !this.history_pending() && this.multi_selected.is_empty(), |el| {
                                                    el.child(
                                                        div()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(rgb(palette.background))
                                                            .border_1()
                                                            .border_color(rgb(palette.border))
                                                            .text_xs()
                                                            .text_color(rgb(palette.muted))
                                                            .child(if cfg!(target_os = "macos") {
                                                                format!("⌥{}", idx + 1)
                                                            } else {
                                                                format!("Alt+{}", idx + 1)
                                                            }),
                                                    )
                                                }),
                                        ),
                                )
                                .child(div().text_xs().truncate().text_color(rgb(palette.muted)).child(meta)),
                        )
                        .into_any_element()
                }
            }
        };
        let logical_index = move |visual| if is_reversed { visible_len - 1 - visual } else { visual };
        let left_rows: Vec<AnyElement> = if use_virtual_list {
            if self.virtual_list.item_count() != visible_len {
                self.sync_virtual_list(visible_len);
            }
            let render = cx.processor(move |this, visual: usize, _, cx| {
                render_row(this, logical_index(visual), cx)
            });
            vec![gpui_kit::list(self.virtual_list.clone(), render).size_full().into_any_element()]
        } else {
            (0..visible_len).map(|i| render_row(self, logical_index(i), cx)).collect()
        };

        let search_bar: AnyElement = div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .key_context("KopipeSearchInput")
                    .child(Input::new(&self.search_input).id("kopipe-search-input")),
            )
            .when(!self.query.is_empty(), |el| {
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
                        .tooltip(make_tooltip("Clear search (Esc)"))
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
                    )),
            )
            .when(
                !matches!(self.category, CategoryTab::Snippets | CategoryTab::Files)
                    && (self.category != CategoryTab::Shell || self.active_shell_cwd.is_some()),
                |el| {
                    let effective_scope_label = if self.category == CategoryTab::Shell {
                        match self.scope {
                            SearchScope::Global => t.all_dirs_label().to_string(),
                            SearchScope::CurrentApp => self
                                .active_shell_cwd
                                .as_deref()
                                .map(|d| format!("Dir ({})", shorten_display_dir(d)))
                                .unwrap_or_else(|| "Dir".to_string()),
                        }
                    } else {
                        scope_label.clone()
                    };
                    el.child(
                        div()
                            .id("scope-pill")
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.surface))
                            .hover(move |s| s.bg(hover_btn_bg))
                            .text_color(if self.scope == SearchScope::Global {
                                rgb(palette.muted)
                            } else {
                                rgb(palette.accent)
                            })
                            .text_xs()
                            .cursor_pointer()
                            .tooltip(make_tooltip(t.tip_scope()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scope = this.scope.next();
                                this.reset_search_selection();
                                this.scroll_list_to_selected();
                                cx.notify();
                            }))
                            .child(icons::icon_glyph(
                                if self.scope == SearchScope::Global {
                                    icons::GLOBE
                                } else if self.category == CategoryTab::Shell {
                                    icons::FOLDER
                                } else {
                                    icons::WINDOW
                                },
                                if self.scope == SearchScope::Global {
                                    rgb(palette.muted)
                                } else {
                                    rgb(palette.accent)
                                },
                            ))
                            .when(!tight_toolbar, |el| el.child(effective_scope_label)),
                    )
                },
            )
            .when(self.category == CategoryTab::Colors, |el| {
                el.child(
                    div()
                        .id("pick-color-btn")
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.accent))
                        .text_color(rgb(palette.background))
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_color_action(&PickColor, window, cx);
                        }))
                        .child(icons::icon_glyph(
                            icons::EYEDROPPER,
                            rgb(palette.background),
                        ))
                        .child("Pick Color"),
                )
            })
            .when(self.category == CategoryTab::Snippets, |el| {
                el.child(
                    div()
                        .id("new-snippet-btn")
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.accent))
                        .text_color(rgb(palette.background))
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_snippet_form(window, cx);
                        }))
                        .child(icons::icon_glyph(icons::PLUS, rgb(palette.background)))
                        .child("New"),
                )
            })
            .child({
                let tab_total = self.tab_item_count(self.category);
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
                            .child(if self.history_pending() {
                                format!("{visible_len} …")
                            } else if self.category.is_active_history() && self.current_search().is_some() {
                                visible_len.to_string()
                            } else {
                                format!("{visible_len}/{tab_total}")
                            }),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(rgb(palette.border))
                            .opacity(0.6),
                    )
            })
            .child(
                div()
                    .id("toggle-expand-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.expanded_preview {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.surface)
                    })
                    .when(!self.expanded_preview, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.expanded_preview {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar, |el| el.hidden())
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
            )
            .child(
                div()
                    .id("toggle-compact-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.compact_mode {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.surface)
                    })
                    .when(!self.compact_mode, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.compact_mode {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar, |el| el.hidden())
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
            )
            .child(
                div()
                    .flex_shrink_0()
                    .when(tight_toolbar, |el| el.hidden())
                    .w(px(1.0))
                    .h(px(14.0))
                    .bg(rgb(palette.border))
                    .opacity(0.6),
            )
            .when(self.one_hand_paste_armed, |el| {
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
                    .id("grab-screen-text-btn")
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .hover(move |s| s.bg(hover_btn_bg))
                    .text_color(rgb(palette.muted))
                    .text_xs()
                    .when(tight_toolbar, |el| el.hidden())
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_ocr()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.grab_screen_text_action(&GrabScreenText, window, cx);
                    }))
                    .child(icons::icon_glyph(icons::OCR, rgb(palette.muted)))
                    .when(!compact_toolbar, |el| el.child("OCR")),
            )
            .child(
                div()
                    .id("saved-bundles-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .hover(move |s| s.bg(hover_btn_bg))
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.saved_bundles()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_bundles(&OpenBundles, window, cx);
                    }))
                    .child(icons::icon_glyph(icons::PACKAGE, rgb(palette.muted))).test_support(),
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
                        rgb(palette.surface)
                    })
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
                    .child(icons::COMMAND),
            )
            .child(
                div()
                    .id("open-help-btn")
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if self.keybind_overlay_open {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.surface)
                    })
                    .when(!self.keybind_overlay_open, |el| {
                        el.hover(move |s| s.bg(hover_btn_bg))
                    })
                    .text_color(if self.keybind_overlay_open {
                        rgb(palette.background)
                    } else {
                        rgb(palette.muted)
                    })
                    .text_xs()
                    .when(tight_toolbar, |el| el.hidden())
                    .cursor_pointer()
                    .tooltip(make_tooltip(t.tip_help()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_keybind_overlay(cx);
                    }))
                    .child(icons::KEYBOARD),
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
                        rgb(palette.surface)
                    })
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
                    .child(icons::SETTINGS),
            )
            .child(
                div()
                    .id("daemon-status-pill")
                    .test_support()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .hover(move |s| s.bg(hover_btn_bg))
                    .text_color(status_badge)
                    .text_xs()
                    .cursor_pointer()
                    .tooltip(make_tooltip(match self.daemon_status {
                        DaemonStatus::Offline => t.start_recording(),
                        DaemonStatus::Failed(error) => t.recorder_hint(error),
                        _ => t.tip_daemon_status(),
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_recording(cx)))
                    .child(icons::icon_glyph(
                        match self.daemon_status {
                            DaemonStatus::Live => icons::DOT_SOLID,
                            DaemonStatus::Paused => icons::INCOGNITO,
                            DaemonStatus::Offline | DaemonStatus::Failed(_) => icons::PLUG_OFF,
                        },
                        match self.daemon_status {
                            DaemonStatus::Live => rgb(0x34D399),
                            DaemonStatus::Paused | DaemonStatus::Failed(_) => rgb(0xF59E0B),
                            DaemonStatus::Offline => rgb(palette.muted),
                        },
                    ))
                    .child(t.recording_status(self.daemon_status)),
            )
            .into_any_element();

        let approval_banner: Option<AnyElement> = self.pending_approval.clone().map(|req| {
            let req_once = req.request_id.clone();
            let req_15m = req.request_id.clone();
            let req_cmd = req.request_id.clone();
            let req_sess = req.request_id.clone();
            let req_deny = req.request_id.clone();
            let has_reason = req.reason.as_deref().is_some_and(|r| !r.trim().is_empty());
            let close_after = req.close_after && matches!(self.right_mode, RightPaneMode::Preview);
            let reason_text = req
                .reason
                .clone()
                .unwrap_or_else(|| "No reason provided".to_string());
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
                                    "MCP Secret Access Request · requester: {}",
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
                        .child(format!("Secret: {} — {}", req.secret_label, reason_text)),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("approve-once-btn")
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.accent))
                                .text_color(rgb(palette.background))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    backend::submit_secret_approval(req_once.clone(), "once");
                                    this.pending_approval = None;
                                    if close_after {
                                        this.close_popup(window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                }))
                                .child(icons::icon_glyph(
                                    icons::CHECK,
                                    rgb(palette.background),
                                ))
                                .child(t.allow_once()),
                        )
                        .child(
                            div()
                                .id("approve-15m-btn")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .border_1()
                                .border_color(rgb(palette.accent))
                                .text_color(rgb(palette.accent))
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    backend::submit_secret_approval(req_15m.clone(), "15m");
                                    this.pending_approval = None;
                                    if close_after {
                                        this.close_popup(window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                }))
                                .child(t.allow_15m()),
                        )
                        .when(has_reason, |el| {
                            el.child(
                                div()
                                    .id("approve-cmd-btn")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .border_1()
                                    .border_color(rgb(palette.accent))
                                    .text_color(rgb(palette.accent))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        backend::submit_secret_approval(req_cmd.clone(), "command");
                                        this.pending_approval = None;
                                        if close_after {
                                            this.close_popup(window, cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }))
                                    .child(t.allow_command()),
                            )
                        })
                        .child(
                            div()
                                .id("approve-session-btn")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .border_1()
                                .border_color(rgb(palette.accent))
                                .text_color(rgb(palette.accent))
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    backend::submit_secret_approval(req_sess.clone(), "session");
                                    this.pending_approval = None;
                                    if close_after {
                                        this.close_popup(window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                }))
                                .child(t.allow_session()),
                        )
                        .child(
                            div()
                                .id("deny-secret-btn")
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.background))
                                .border_1()
                                .border_color(rgb(palette.border))
                                .text_color(rgb(palette.muted))
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    backend::submit_secret_approval(req_deny.clone(), "deny");
                                    this.pending_approval = None;
                                    if close_after {
                                        this.close_popup(window, cx);
                                    } else {
                                        cx.notify();
                                    }
                                }))
                                .child(icons::icon_glyph(icons::CLOSE, rgb(palette.muted)))
                                .child(t.deny()),
                        ),
                )
                .into_any_element()
        });

        let mut body_sections: Vec<AnyElement> = Vec::with_capacity(5);
        if self.settings_open {
            let settings_panel = self.render_settings_view(cx);
            if is_reversed {
                body_sections.push(settings_panel);
                if let Some(banner) = approval_banner {
                    body_sections.push(banner);
                }
                body_sections.push(search_bar);
            } else {
                body_sections.push(search_bar);
                if let Some(banner) = approval_banner {
                    body_sections.push(banner);
                }
                body_sections.push(settings_panel);
            }
        } else {
            let visible_tabs = self.visible_tabs();
            let category_tabs: AnyElement = div()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("tabs-prev-btn")
                        .flex_shrink_0()
                        .px_1p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.surface))
                        .hover(move |s| s.bg(hover_btn_bg))
                        .text_color(rgb(palette.muted))
                        .text_xs()
                        .cursor_pointer()
                        .tooltip(make_tooltip("Previous Tab (Shift+Tab)"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.prev_category(&PrevCategory, window, cx);
                        }))
                        .child("‹"),
                )
                .child(
                    div()
                        .id("cat-tabs-scroll")
                        .track_scroll(&self.tabs_scroll)
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .overflow_x_scroll()
                        .gap_1()
                        .text_xs()
                        .children(visible_tabs.into_iter().enumerate().map(|(tab_idx, tab)| {
                            let active = tab == self.category;
                            let count = if self.query.trim().is_empty() {
                                self.tab_item_count(tab)
                            } else if active && !self.history_pending() {
                                visible_len
                            } else if tab.is_active_history() && self.current_search().is_some_and(|s| !s.pending()) {
                                self.tab_item_count(tab)
                            } else {
                                0
                            };
                            let shortcut_badge = match tab_idx {
                                0..=8 => Some(format!("{}", tab_idx + 1)),
                                9 => Some("0".to_string()),
                                10 => Some("-".to_string()),
                                11 => Some("=".to_string()),
                                _ => None,
                            };
                            let (bg, fg) = if active {
                                (rgb(palette.accent), rgb(palette.background))
                            } else {
                                (rgb(palette.surface), rgb(palette.muted))
                            };
                            div()
                                .id(("cat-tab", tab as usize))
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(bg)
                                .when(!active, |el| el.hover(move |s| s.bg(hover_btn_bg)))
                                .text_color(fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.switch_to_tab(tab, window, cx);
                                }))
                                .when_some(shortcut_badge, |el, badge| {
                                    el.child(div().text_xs().opacity(0.55).child(badge))
                                })
                                .child(icons::icon_glyph(icons::category_icon(tab), fg))
                                .child(t.tab_label(tab.as_str()))
                                .when(count > 0, |el| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .opacity(0.75)
                                            .child(format!("{count}")),
                                    )
                                })
                        })),
                )
                .child(
                    div()
                        .id("tabs-next-btn")
                        .flex_shrink_0()
                        .px_1p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.surface))
                        .hover(move |s| s.bg(hover_btn_bg))
                        .text_color(rgb(palette.muted))
                        .text_xs()
                        .cursor_pointer()
                        .tooltip(make_tooltip("Next Tab (Tab)"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.next_category(&NextCategory, window, cx);
                        }))
                        .child("›"),
                )
                .into_any_element();

            let multi_select_banner = batch_active.then(|| {
                let n = self.multi_selected.len();
                let keys = if can_paste_batch {
                    t.pick(
                        "selected   Enter  Paste in order   ·   Esc  Clear",
                        "件を選択中   Enter  番号順に貼る   ·   Esc  解除",
                        "项已选   Enter  按编号粘贴   ·   Esc  取消选择",
                        "개 선택   Enter  번호순 붙여넣기   ·   Esc  선택 해제",
                    )
                } else {
                    t.pick(
                        "selected   Esc  Clear",
                        "件を選択中   Esc  解除",
                        "项已选   Esc  取消选择",
                        "개 선택   Esc  선택 해제",
                    )
                };
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .border_1()
                    .border_color(rgb(palette.accent))
                    .text_xs()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .text_color(rgb(palette.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icons::icon_glyph(
                                icons::MULTI_SELECT,
                                rgb(palette.accent),
                            ))
                            .child(format!("{n} {keys}")),
                    )
                    .when(self.category.can_bundle(), |el| el.child(
                        action_button_with_icon(icons::PACKAGE, t.bundle_btn(), false, &palette, "selection-bundle")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.create_bundle_action(&CreateBundle, window, cx);
                            })),
                    ))
                    .into_any_element()
            });

            let hide_right =
                self.compact_mode && matches!(self.right_mode, RightPaneMode::Preview);
            let hide_left = matches!(
                self.right_mode,
                RightPaneMode::InlineImageEdit(_)
                    | RightPaneMode::InlineTextEdit { .. }
                    | RightPaneMode::NewHistoryForm { .. }
            ) || (self.expanded_preview && matches!(self.right_mode, RightPaneMode::Preview));

            let show_guide = visible_len == 0
                && self.category.is_active_history()
                && !self.history_pending()
                && matches!(self.right_mode, RightPaneMode::Preview);
            let main_panes: AnyElement = div()
                .h_flex()
                .flex_1()
                .min_h_0()
                .gap_3()
                .when(show_guide, |el| el.child(self.empty_history(cx)))
                .when(!show_guide && !hide_left, |el| {
                    el.child(
                        div()
                            .id("left-list-scroll")
                            .track_scroll(&self.list_scroll)
                            .v_flex()
                            .when(hide_right, |el| el.flex_1())
                            .when(!hide_right, |el| {
                                let left_w = (width * 0.38).clamp(210.0, 480.0);
                                el.w(px(left_w))
                            })
                            .h_full()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .p_1p5()
                            .gap_1()
                            .when(!use_virtual_list, |el| el.overflow_y_scroll())
                            .when(visible_len == 0, |el| {
                                let (icon, msg, loading) = match self.category {
                                    CategoryTab::Trash if matches!(self.trash_load, trash::Load::Failed) => {
                                        (icons::TRASH, t.pick("Could not load Trash", "ゴミ箱を読み込めませんでした", "无法加载回收站", "휴지통을 불러오지 못했습니다"), false)
                                    }
                                    CategoryTab::Trash if !matches!(self.trash_load, trash::Load::Ready) => {
                                        (icons::SYNC, t.pick("Loading Trash…", "ゴミ箱を読み込み中…", "正在加载回收站…", "휴지통을 불러오는 중…"), true)
                                    }
                                    _ if self.history_pending() => {
                                        (icons::SYNC, t.pick("Searching…", "検索中…", "搜索中…", "검색 중…"), true)
                                    }
                                    CategoryTab::Files if !self.files_loaded => {
                                        (icons::SYNC, t.loading_files(), true)
                                    }
                                    CategoryTab::Shell if !self.shell_loaded => {
                                        (icons::SYNC, t.loading_shell(), true)
                                    }
                                    CategoryTab::Secrets if !self.secrets_loaded => {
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
                                    CategoryTab::Timeline if !self.history_loaded || !self.shell_loaded => {
                                        (icons::SYNC, t.loading_shell(), true)
                                    }
                                    CategoryTab::Timeline => {
                                        (icons::HISTORY, t.empty_timeline(), false)
                                    }
                                    CategoryTab::Trash if self.query.trim().is_empty() =>
                                        (icons::TRASH, t.pick("Trash is empty", "ゴミ箱は空です", "回收站为空", "휴지통이 비어 있습니다"), false),
                                    _ => (icons::SEARCH, t.empty_no_match(), false),
                                };
                                el.items_center().justify_center().child(
                                    render_empty_state(icon, msg, loading, &palette),
                                )
                            })
                            .when(visible_len > 0 && is_reversed && !use_virtual_list, |el| {
                                el.child(div().flex_1().min_h_0())
                            })
                            .children(left_rows),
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
                            .child(right_pane_content),
                    )
                })
                .into_any_element();

            let search_help_bar: Option<AnyElement> = self.search_help_open.then(|| {
                let chips: &[(&str, &str)] = if self.category == CategoryTab::Shell {
                    &[
                        ("after:today", "today"),
                        ("after:24h", "24h"),
                        ("after:7d", "7d"),
                        ("after:2026-12-01", "YYYY-MM-DD"),
                        ("before:1d", "before"),
                        ("dir:", "directory"),
                        ("len:>20", "length"),
                    ]
                } else {
                    &[
                        ("after:today", "today"),
                        ("after:24h", "24h"),
                        ("after:7d", "7d"),
                        ("after:2026-12-01", "YYYY-MM-DD"),
                        ("before:1d", "before"),
                        ("app:", "app"),
                        ("kind:url", "kind"),
                        ("len:>100", "length"),
                        ("uses:>2", "uses"),
                        ("dir:", "dir"),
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
                                this.insert_search_filter_token(&tok_owned, window, cx);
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

            let shell_dir_bar: Option<AnyElement> =
                (self.category == CategoryTab::Shell).then(|| {
                    let top_dirs = self.top_shell_dirs(6);
                    if top_dirs.is_empty() {
                        return None;
                    }
                    let active_dir_token = self
                        .query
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
                                    .text_color(if active_dir_token.is_none() {
                                        rgb(palette.background)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_shell_dir_filter(None, window, cx);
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
                                            this.set_shell_dir_filter(None, window, cx);
                                        } else {
                                            this.set_shell_dir_filter(Some(&dir_click), window, cx);
                                        }
                                    }))
                                    .child(format!("{dir} ({cnt})"))
                            }))
                            .into_any_element(),
                    )
                })
                .flatten();

            let active_filters = self.active_search_filter_tokens();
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
                            .text_xs()
                            .text_color(rgb(palette.selection_fg))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_search_filter_token(&tok_remove, window, cx);
                            }))
                            .child(tok)
                            .child(icons::icon_glyph(icons::CLOSE, rgb(palette.accent)))
                    }))
                    .into_any_element()
            });

            let prompt_role_bar: Option<AnyElement> =
                (self.category == CategoryTab::Prompts).then(|| {
                    let roles = [
                        (PromptRoleFilter::All, "All"),
                        (PromptRoleFilter::Prompts, "Prompts"),
                        (PromptRoleFilter::Responses, "Responses"),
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
                            let active = self.prompt_role_filter == role;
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
                                    this.prompt_role_filter = role;
                                    this.reset_search_selection();
                                    this.scroll_list_to_selected();
                                    cx.notify();
                                }))
                                .child(label)
                        }))
                        .into_any_element()
                });

            if is_reversed {
                body_sections.push(main_panes);
                if let Some(banner) = multi_select_banner {
                    body_sections.push(banner);
                }
                if let Some(bar) = prompt_role_bar {
                    body_sections.push(bar);
                }
                if let Some(bar) = shell_dir_bar {
                    body_sections.push(bar);
                }
                body_sections.push(category_tabs);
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
                body_sections.push(category_tabs);
                if let Some(bar) = prompt_role_bar {
                    body_sections.push(bar);
                }
                if let Some(bar) = shell_dir_bar {
                    body_sections.push(bar);
                }
                if let Some(banner) = multi_select_banner {
                    body_sections.push(banner);
                }
                body_sections.push(main_panes);
            }
        }

        div()
            .key_context("KopipePopup")
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.pending_paste = None))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::quit_on_input_escape))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::extend_select_next))
            .on_action(cx.listener(Self::extend_select_prev))
            .on_action(cx.listener(Self::next_category))
            .on_action(cx.listener(Self::prev_category))
            .on_action(cx.listener(Self::cycle_scope))
            .on_action(cx.listener(Self::toggle_pin))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::undo_last_delete))
            .on_action(cx.listener(Self::edit_selected))
            .on_action(cx.listener(Self::new_snippet_action))
            .on_action(cx.listener(|this, _: &SelectQuery, window, cx| {
                if this.query.is_empty() {
                    this.new_snippet_action(&NewSnippet, window, cx);
                } else {
                    this.search_input.update(cx, |input, cx| input.select_all(window, cx));
                }
            }))
            .on_action(cx.listener(Self::pick_color_action))
            .on_action(cx.listener(Self::toggle_settings))
            .on_action(cx.listener(Self::toggle_compact_mode))
            .on_action(cx.listener(Self::toggle_expand_preview))
            .on_action(cx.listener(|this, _: &OpenReaderView, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview)
                    && !matches!(
                        this.category,
                        CategoryTab::Snippets
                            | CategoryTab::Files
                            | CategoryTab::Shell
                            | CategoryTab::Secrets
                            | CategoryTab::Timeline
                    )
                {
                    let visible = this.visible_history();
                    if let Some(item) = visible
                        .get(this.selected_idx.min(visible.len().saturating_sub(1)))
                        .copied()
                        && item.kind == ContentKind::Image
                        && let Some(hash) = item.blob_hash.as_deref()
                    {
                        let p = this.blob_path_for(hash);
                        if p.exists() {
                            this.image_lightbox = Some(p);
                            cx.notify();
                            return;
                        }
                    }
                }
                this.open_reader_view(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_command_palette(window, cx);
            }))
            .on_action(cx.listener(Self::open_selected_url))
            .on_action(cx.listener(Self::paste_selected))
            .on_action(cx.listener(Self::copy_only_selected))
            .on_action(cx.listener(Self::confirm_edit_paste))
            .on_action(cx.listener(Self::save_edit_and_paste))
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
            .on_action(cx.listener(|this, _: &SwitchTab1, window, cx| {
                this.switch_to_tab_index(0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab2, window, cx| {
                this.switch_to_tab_index(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab3, window, cx| {
                this.switch_to_tab_index(2, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab4, window, cx| {
                this.switch_to_tab_index(3, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab5, window, cx| {
                this.switch_to_tab_index(4, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab6, window, cx| {
                this.switch_to_tab_index(5, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab7, window, cx| {
                this.switch_to_tab_index(6, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab8, window, cx| {
                this.switch_to_tab_index(7, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab9, window, cx| {
                this.switch_to_tab_index(8, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab10, window, cx| {
                this.switch_to_tab_index(9, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab11, window, cx| {
                this.switch_to_tab_index(10, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab12, window, cx| {
                this.switch_to_tab_index(11, window, cx);
            }))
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
            .on_action(cx.listener(|this, _: &ImageToolCrop, _, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.tool = ImageEditTool::Crop;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolHighlight, _, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.tool = ImageEditTool::Highlight;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolMosaic, _, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.tool = ImageEditTool::Mosaic;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageToolArrow, _, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.tool = ImageEditTool::Arrow;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ImageUndo, _, cx| {
                if let RightPaneMode::InlineImageEdit(st) = &mut this.right_mode {
                    st.undo();
                    cx.notify();
                }
            }))
            .relative()
            .on_modifiers_changed(cx.listener(Self::handle_modifiers_changed))
            .capture_key_down(cx.listener(|this, _, _, cx| {
                this.cancel_ctrl_hold(cx);
            }))
            .on_key_down(cx.listener(|this, _, _, cx| {
                this.cancel_ctrl_hold(cx);
            }))
            .v_flex()
            .size_full()
            .font(Font {
                family: self.ui_font.clone(),
                fallbacks: Some(self.ui_font_fallbacks.clone()),
                ..Font::default()
            })
            .rounded_xl()
            .overflow_hidden()
            .bg(self.bg_alpha())
            .text_color(rgb(palette.foreground))
            .p_3()
            .gap_2p5()
            .children(body_sections)
            .when_some(self.render_reader_overlay(cx), |el, overlay| {
                el.child(overlay)
            })
            // Floating toast notification (positioned clear of top/bottom action bars)
            .when_some(self.toast.clone(), |el, msg| {
                let toast_top = is_reversed && !self.settings_open;
                let undo_id = self.last_trashed_id;
                el.child(
                    div()
                        .absolute()
                        .when(toast_top, |el| el.top(px(54.0)))
                        .when(!toast_top, |el| el.bottom(px(56.0)))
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
                        .when_some(undo_id, |el, id| {
                            el.child(
                                div()
                                    .id("toast-undo-delete-btn")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.background))
                                    .text_color(rgb(palette.accent))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.restore_trashed_item(id, cx);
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
            })
            .when(self.keybind_overlay_open, |el| {
                el.child(self.render_keybind_overlay(cx))
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DateBucket {
    Today,
    Yesterday,
    ThisWeek,
    Earlier,
}

fn date_bucket(now_ms: i64, ts_ms: i64) -> DateBucket {
    let diff_ms = (now_ms - ts_ms).max(0);
    const DAY_MS: i64 = 86_400_000;
    if diff_ms < DAY_MS {
        DateBucket::Today
    } else if diff_ms < 2 * DAY_MS {
        DateBucket::Yesterday
    } else if diff_ms < 7 * DAY_MS {
        DateBucket::ThisWeek
    } else {
        DateBucket::Earlier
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

fn render_date_separator(label: &'static str, palette: &ThemePalette) -> AnyElement {
    div()
        .h_flex()
        .items_center()
        .gap_2()
        .px_2()
        .pt_1()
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
    let (bg, fg) = if primary {
        (rgb(palette.accent), rgb(palette.background))
    } else {
        (rgb(palette.background), rgb(palette.foreground))
    };
    let hover_bg = if primary {
        hex_alpha(palette.accent, 0.85)
    } else {
        hex_alpha(palette.selection_bg, 0.65)
    };
    div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .text_color(fg)
        .cursor_pointer()
        .child(label.to_string())
}

fn action_button_with_icon(
    icon: &'static str,
    label: &str,
    primary: bool,
    palette: &ThemePalette,
    id: &'static str,
) -> Stateful<Div> {
    let (bg, fg) = if primary {
        (rgb(palette.accent), rgb(palette.background))
    } else {
        (rgb(palette.background), rgb(palette.foreground))
    };
    let hover_bg = if primary {
        hex_alpha(palette.accent, 0.85)
    } else {
        hex_alpha(palette.selection_bg, 0.65)
    };
    div()
        .id(id)
        .h_flex()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .text_color(fg)
        .cursor_pointer()
        .child(icons::icon_glyph(icon, fg))
        .when(!label.is_empty(), |el| el.child(label.to_string()))
}

fn bind_kopipe_keys(cx: &mut App) {
    bundles::bind_keys(cx);
    cx.bind_keys([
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
        KeyBinding::new("tab", NextCategory, Some("KopipePopup")),
        KeyBinding::new("shift-tab", PrevCategory, Some("KopipePopup")),
        KeyBinding::new("ctrl-f", CycleScope, Some("KopipePopup")),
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
        KeyBinding::new("down", SelectNext, Some("KopipePaletteInput > Input")),
        KeyBinding::new("ctrl-n", SelectNext, Some("KopipePaletteInput > Input")),
        KeyBinding::new("up", SelectPrev, Some("KopipePaletteInput > Input")),
        KeyBinding::new("ctrl-p", SelectPrev, Some("KopipePaletteInput > Input")),
        KeyBinding::new("ctrl-o", OpenSelectedUrl, Some("KopipePopup")),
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
        KeyBinding::new("ctrl-1", SwitchTab1, Some("KopipePopup")),
        KeyBinding::new("ctrl-2", SwitchTab2, Some("KopipePopup")),
        KeyBinding::new("ctrl-3", SwitchTab3, Some("KopipePopup")),
        KeyBinding::new("ctrl-4", SwitchTab4, Some("KopipePopup")),
        KeyBinding::new("ctrl-5", SwitchTab5, Some("KopipePopup")),
        KeyBinding::new("ctrl-6", SwitchTab6, Some("KopipePopup")),
        KeyBinding::new("ctrl-7", SwitchTab7, Some("KopipePopup")),
        KeyBinding::new("ctrl-8", SwitchTab8, Some("KopipePopup")),
        KeyBinding::new("ctrl-9", SwitchTab9, Some("KopipePopup")),
        KeyBinding::new("ctrl-0", SwitchTab10, Some("KopipePopup")),
        KeyBinding::new("ctrl--", SwitchTab11, Some("KopipePopup")),
        KeyBinding::new("ctrl-=", SwitchTab12, Some("KopipePopup")),
        KeyBinding::new("ctrl-shift-s", SaveToFile, Some("KopipePopup")),
        KeyBinding::new("ctrl-shift-e", OpenExternalEditor, Some("KopipePopup")),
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
        KeyBinding::new("ctrl-z", ImageUndo, Some("KopipeImageEdit")),
    ]);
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
    let mut w = requested_w.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
    let mut h = requested_h.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
    if let Some(disp) = display_size {
        let max_w = (f32::from(disp.width) - 32.0).max(480.0);
        let max_h = (f32::from(disp.height) - 80.0).max(360.0);
        w = w.min(max_w);
        h = h.min(max_h);
    }
    (w, h)
}

fn open_kopipe_window(
    palette: ThemePalette,
    target_window: Option<WindowContext>,
    initial_tab: CategoryTab,
    resident: bool,
    approval: Option<(SecretApprovalPrompt, std::time::Instant)>,
    cx: &mut App,
) -> Task<Option<popup::ResidentPopup>> {
    let cfg = KopipeConfig::load_or_default();
    let display_size = cx.primary_display().map(|d| d.bounds().size);
    let (win_w, win_h) = fit_popup_size_to_display(cfg.ui.width, cfg.ui.height, display_size);
    let placement = kopipe_platform::resolve_popup_position(&cfg.ui.position, win_w, win_h);
    let (placed_w, placed_h) = placement
        .map(|p| (p.width, p.height))
        .unwrap_or((win_w, win_h));
    let layout_direction = placement
        .map(|p| p.layout_direction())
        .unwrap_or(PopupLayoutDirection::TopToBottom);

    #[cfg(target_os = "linux")]
    let kind = {
        let (anchor, margin, exclusive_zone) = if let Some(pos) = placement {
            (
                Anchor::TOP | Anchor::LEFT,
                Some((px(pos.top), px(0.0), px(0.0), px(pos.left))),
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
    };
    #[cfg(not(target_os = "linux"))]
    let kind = WindowKind::PopUp;

    #[cfg(target_os = "windows")]
    let initial_bounds = placement
        .map(|pos| {
            Bounds::new(
                Point::new(px(pos.left), px(pos.top)),
                size(px(placed_w), px(placed_h)),
            )
        })
        .unwrap_or_else(|| Bounds::centered(None, size(px(win_w), px(win_h)), cx));
    #[cfg(not(target_os = "windows"))]
    let initial_bounds = Bounds::centered(None, size(px(placed_w), px(placed_h)), cx);

    let overlay_options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(initial_bounds)),
        titlebar: None,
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
        cx.new(|cx| {
            KopipeWindow::new(
                palette.clone(),
                target_window.clone(),
                initial_tab,
                layout_direction,
                resident,
                window,
                cx,
            )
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
                            KopipeWindow::new(
                                fallback_palette.clone(),
                                fallback_target.clone(),
                                initial_tab,
                                PopupLayoutDirection::TopToBottom,
                                resident,
                                window,
                                cx,
                            )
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

pub fn run_ui(target_window: Option<WindowContext>, initial_tab: CategoryTab) {
    let palette = kopipe_platform::load_platform_theme();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            configure_system_fonts(cx);
            bind_kopipe_keys(cx);
            open_kopipe_window(palette, target_window, initial_tab, false, None, cx).detach();
        });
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
    initial_target: Option<WindowContext>,
) -> anyhow::Result<()> {
    let sock_path = default_ui_socket_path();
    let listener = bind_ui_listener(&sock_path)?;
    let _cleanup = SocketCleanupGuard(sock_path);

    // Pre-warm the embedded Japanese Romaji dictionary once per resident process.
    thread::spawn(kopipe_core::warm_romaji_dictionary);

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(stream) = incoming else {
                continue;
            };
            let tx = tx.clone();
            let _ = handle_ui_connection(stream, move |cmd| match cmd {
                UiCommand::Ping => UiResponse::Pong,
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
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            configure_system_fonts(cx);
            bind_kopipe_keys(cx);

            let initial = initial_open.map(|tab| {
                let palette = kopipe_platform::load_platform_theme();
                open_kopipe_window(palette, initial_target, tab, true, None, cx)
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

pub(crate) const EMBEDDED_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/OpenMonoNerd-Regular.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-Medium.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-SemiBold.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-Bold.ttf"),
    include_bytes!("../assets/fonts/NotoSansMonoCJKjp-VF.otf"),
];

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

pub fn filter_history_items<'a>(
    items: &'a [HistoryItem],
    category: CategoryTab,
    query: &str,
    app_filter: Option<&str>,
    host_filter: Option<&str>,
) -> Vec<&'a HistoryItem> {
    filter_history_indices(items, category, query, app_filter, host_filter, true)
        .into_iter()
        .map(|i| &items[i])
        .collect()
}

fn filter_history_indices(
    items: &[HistoryItem],
    category: CategoryTab,
    query: &str,
    app_filter: Option<&str>,
    host_filter: Option<&str>,
    romaji_search: bool,
) -> Vec<usize> {
    if items.is_empty() {
        return Vec::new();
    }
    if query.is_empty() && app_filter.is_none() && host_filter.is_none() && matches!(category, CategoryTab::All | CategoryTab::Trash) {
        return (0..items.len()).collect();
    }
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    let mut filtered: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            if !category.matches_history(item) {
                return false;
            }
            if let Some(app) = app_filter
                && item
                    .source_app
                    .as_deref()
                    .is_none_or(|a| !a.eq_ignore_ascii_case(app))
            {
                return false;
            }
            if let Some(host) = host_filter
                && item.host_id != host
            {
                return false;
            }
            matcher.matches_item(item)
        })
        .map(|(i, _)| i)
        .collect();
    if !matcher.is_empty() {
        filtered.sort_by_cached_key(|&i| std::cmp::Reverse(matcher.score_item(&items[i])));
    }
    filtered
}

pub fn filter_snippets<'a>(bundle: &'a SnippetBundle, query: &str) -> Vec<&'a Snippet> {
    filter_snippets_with_romaji(bundle, query, true)
}

fn filter_snippets_with_romaji<'a>(
    bundle: &'a SnippetBundle,
    query: &str,
    romaji_search: bool,
) -> Vec<&'a Snippet> {
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    if matcher.is_empty() {
        return bundle.snippets.iter().collect();
    }
    let folder_map: HashMap<Ulid, &str> = bundle
        .folders
        .iter()
        .map(|f| (f.id, f.name.as_str()))
        .collect();
    bundle
        .snippets
        .iter()
        .filter(|s| {
            let folder = s.folder_id.and_then(|id| folder_map.get(&id).copied());
            matches_snippet(&matcher, s, folder)
        })
        .collect()
}

pub fn filter_recent_files<'a>(files: &'a [RecentFile], query: &str) -> Vec<&'a RecentFile> {
    filter_recent_files_with_romaji(files, query, true)
}

fn filter_recent_files_with_romaji<'a>(
    files: &'a [RecentFile],
    query: &str,
    romaji_search: bool,
) -> Vec<&'a RecentFile> {
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    if matcher.is_empty() {
        return files.iter().collect();
    }
    files
        .iter()
        .filter(|f| {
            matcher.matches_text(&f.file_name) || matcher.matches_text(&f.folder_label)
        })
        .collect()
}

pub fn filter_shell_history<'a>(
    entries: &'a [ShellHistoryEntry],
    query: &str,
) -> Vec<&'a ShellHistoryEntry> {
    filter_shell_history_with_romaji(entries, query, true)
}

fn filter_shell_history_with_romaji<'a>(
    entries: &'a [ShellHistoryEntry],
    query: &str,
    romaji_search: bool,
) -> Vec<&'a ShellHistoryEntry> {
    let matcher = KopipeMatcher::with_romaji(query, romaji_search);
    if matcher.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|e| {
            matcher.matches_shell_entry(&e.command, &e.shell, e.cwd.as_deref(), e.timestamp_ms)
        })
        .collect()
}

fn compact_preview(item: &HistoryItem) -> String {
    let cleaned_owned;
    let raw = match item.text_content.as_deref() {
        Some(text) if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) => {
            cleaned_owned = kopipe_core::clean_agent_prompt_text(text);
            cleaned_owned.as_str()
        }
        Some(text) => text,
        None => "[binary]",
    };
    if item.kind == ContentKind::Url {
        return history::compact_url(raw);
    }
    let mut chars = raw.trim_start().chars();
    let mut out: String = chars.by_ref().take(42).collect::<String>().replace(['\n', '\r', '\t'], " ");
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

fn is_structured_filter_token(tok: &str) -> bool {
    let low = tok.to_ascii_lowercase();
    for prefix in [
        "after:", "before:", "app:", "kind:", "dir:", "cwd:", "len:", "uses:",
    ] {
        if let Some(rest) = low.strip_prefix(prefix)
            && !rest.is_empty()
        {
            return true;
        }
    }
    false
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
    use super::{CategoryTab, filter_history_items, format_bytes};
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
    fn filters_by_category_scope_and_romaji_kanji_query() {
        let items = vec![
            sample_item("日本語の検索テスト", ContentKind::Text, "ghostty", true),
            sample_item("https://atuin.sh/", ContentKind::Url, "firefox", false),
            sample_item("#89B4FA", ContentKind::Color, "hyprpicker", false),
        ];

        assert_eq!(
            filter_history_items(&items, CategoryTab::All, "kennsaku", None, None).len(),
            1
        );
        assert_eq!(
            filter_history_items(&items, CategoryTab::All, "", Some("firefox"), None).len(),
            1
        );
        assert_eq!(
            filter_history_items(&items, CategoryTab::All, "", None, Some("host-1")).len(),
            3
        );
        assert_eq!(
            filter_history_items(&items, CategoryTab::All, "", None, Some("host-2")).len(),
            0
        );
        assert_eq!(
            filter_history_items(&items, CategoryTab::Pinned, "", None, None).len(),
            1
        );
    }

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
