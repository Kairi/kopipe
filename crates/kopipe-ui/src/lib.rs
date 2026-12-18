mod backend;
mod image_editor;

use backend::{DaemonStatus, load_initial_data};
use gpui_kit::component::input::{
    Escape as InputEscape, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::*;
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use image_editor::{ImageEditTool, ImageEditorState};
use kopipe_core::{
    BuiltinContext, ColorFormat, ContentKind, CustomPlaceholder, HistoryItem, ImageEditOp,
    KopipeMatcher, PasteStrategy, PlaceholderKind, Snippet, SnippetBundle, ThemePalette,
    WindowContext, expand_template, extract_custom_placeholders, matches_snippet, parse_color,
};
use kopipe_platform_linux::RecentFile;
use kopipe_store::now_ms;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::thread;
use ulid::Ulid;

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
        CycleScope,
        TogglePin,
        DeleteSelected,
        EditSelected,
        NewSnippet,
        PickColor,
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
    ]
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryTab {
    All,
    Pinned,
    Snippets,
    Text,
    Images,
    Links,
    Files,
    Colors,
}

impl CategoryTab {
    pub const ALL: [CategoryTab; 8] = [
        Self::All,
        Self::Pinned,
        Self::Snippets,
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
            Self::Snippets => "Snippets",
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

    pub fn matches_history(self, item: &HistoryItem) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => item.pinned,
            Self::Snippets | Self::Files => false,
            Self::Text => matches!(item.kind, ContentKind::Text | ContentKind::Code),
            Self::Images => item.kind == ContentKind::Image,
            Self::Links => item.kind == ContentKind::Url,
            Self::Colors => item.kind == ContentKind::Color,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    Global,
    CurrentApp,
    ThisHost,
}

impl SearchScope {
    pub fn next(self) -> Self {
        match self {
            Self::Global => Self::CurrentApp,
            Self::CurrentApp => Self::ThisHost,
            Self::ThisHost => Self::Global,
        }
    }

    pub fn label(self, app_class: Option<&str>, hostname: &str) -> String {
        match self {
            Self::Global => "Scope: Global".to_string(),
            Self::CurrentApp => format!("Scope: App ({})", app_class.unwrap_or("any")),
            Self::ThisHost => format!("Scope: Host ({hostname})"),
        }
    }
}

enum PlaceholderField {
    Text(Entity<InputState>),
    Choice { options: Vec<String>, selected: usize },
}

enum RightPaneMode {
    Preview,
    InlineTextEdit {
        item_id: Ulid,
        editor: Entity<TextareaState>,
    },
    InlineImageEdit(ImageEditorState),
    SnippetVariableForm {
        snippet: Snippet,
        placeholders: Vec<CustomPlaceholder>,
        fields: Vec<PlaceholderField>,
        strategy: PasteStrategy,
        _subs: Vec<Subscription>,
    },
    NewSnippetForm {
        folder_input: Entity<InputState>,
        title_input: Entity<InputState>,
        body_input: Entity<TextareaState>,
    },
}

pub struct KopipeWindow {
    palette: ThemePalette,
    ui_font: SharedString,
    search_input: Entity<InputState>,
    query: String,
    category: CategoryTab,
    scope: SearchScope,
    host_id: String,
    hostname: String,
    items: Vec<HistoryItem>,
    snippets: SnippetBundle,
    recent_files: Vec<RecentFile>,
    selected_idx: usize,
    daemon_status: DaemonStatus,
    target_window: Option<WindowContext>,
    blobs_dir: PathBuf,
    right_mode: RightPaneMode,
    _subscriptions: Vec<Subscription>,
}

impl KopipeWindow {
    pub fn new(
        palette: ThemePalette,
        target_window: Option<WindowContext>,
        initial_tab: CategoryTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        thread::spawn(kopipe_core::warm_romaji_dictionary);

        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search history & snippets (Romaji supported)...")
                .clean_on_escape()
        });
        window.focus(&search_input.focus_handle(cx), cx);

        let sub = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.query = state.read(cx).value().to_string();
                    this.selected_idx = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    if !matches!(this.right_mode, RightPaneMode::Preview) {
                        return;
                    }
                    let strategy = if *shift {
                        PasteStrategy::CopyOnly
                    } else {
                        PasteStrategy::Auto
                    };
                    this.activate_selected(strategy, window, cx);
                }
                _ => {}
            },
        );

        let data = load_initial_data();
        let blobs_dir = kopipe_core::default_data_dir().join("blobs");
        let ui_font = Theme::global(cx).font_family.clone();

        Self {
            palette,
            ui_font,
            search_input,
            query: String::new(),
            category: initial_tab,
            scope: SearchScope::Global,
            host_id: data.host_id,
            hostname: data.hostname,
            items: data.items,
            snippets: data.snippets,
            recent_files: data.recent_files,
            selected_idx: 0,
            daemon_status: data.status,
            target_window,
            blobs_dir,
            right_mode: RightPaneMode::Preview,
            _subscriptions: vec![sub],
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

    fn visible_history(&self) -> Vec<&HistoryItem> {
        let app_filter = match self.scope {
            SearchScope::CurrentApp => self
                .target_window
                .as_ref()
                .map(|w| w.app_class.as_str())
                .filter(|s| !s.is_empty()),
            _ => None,
        };
        let host_filter = match self.scope {
            SearchScope::ThisHost if !self.host_id.is_empty() => Some(self.host_id.as_str()),
            _ => None,
        };
        filter_history_items(
            &self.items,
            self.category,
            &self.query,
            app_filter,
            host_filter,
        )
    }

    fn visible_snippets(&self) -> Vec<&Snippet> {
        filter_snippets(&self.snippets, &self.query)
    }

    fn visible_recent_files(&self) -> Vec<&RecentFile> {
        filter_recent_files(&self.recent_files, &self.query)
    }

    fn visible_len(&self) -> usize {
        match self.category {
            CategoryTab::Snippets => self.visible_snippets().len(),
            CategoryTab::Files => self.visible_recent_files().len(),
            _ => self.visible_history().len(),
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

    fn activate_index(
        &mut self,
        index: usize,
        strategy: PasteStrategy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.category == CategoryTab::Snippets {
            let Some(snip) = self.visible_snippets().get(index).copied().cloned() else {
                return;
            };
            self.activate_snippet(snip, strategy, window, cx);
            return;
        }
        if self.category == CategoryTab::Files {
            let Some(file) = self.visible_recent_files().get(index).copied().cloned() else {
                return;
            };
            if strategy == PasteStrategy::CopyOnly {
                backend::paste_text(
                    file.path.to_string_lossy().to_string(),
                    PasteStrategy::CopyOnly,
                    self.target_window.clone(),
                );
            } else {
                backend::paste_file_uri(file.file_uri, strategy, self.target_window.clone());
            }
            cx.quit();
            return;
        }
        let Some(item) = self.visible_history().get(index).copied().cloned() else {
            return;
        };
        backend::paste_item(&item, strategy, self.target_window.clone());
        cx.quit();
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
            backend::mark_snippet_used(snippet.id);
            backend::paste_text(expanded, strategy, self.target_window.clone());
            cx.quit();
            return;
        }

        let mut fields = Vec::with_capacity(placeholders.len());
        let mut subs = Vec::new();
        let mut first_input: Option<Entity<InputState>> = None;

        for ph in &placeholders {
            match &ph.kind {
                PlaceholderKind::Text { default_value } => {
                    let name = ph.name.clone();
                    let default_val = default_value.clone();
                    let entity = cx.new(|cx| {
                        let mut st = InputState::new(window, cx).placeholder(format!("Enter {name}..."));
                        if !default_val.is_empty() {
                            st = st.default_value(default_val);
                        }
                        st
                    });
                    if first_input.is_none() {
                        first_input = Some(entity.clone());
                    }
                    let sub = cx.subscribe_in(
                        &entity,
                        window,
                        |this, _, event: &InputEvent, window, cx| match event {
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter { .. } => {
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
                    });
                }
            }
        }

        if let Some(first) = first_input {
            window.focus(&first.focus_handle(cx), cx);
        }

        self.right_mode = RightPaneMode::SnippetVariableForm {
            snippet,
            placeholders,
            fields,
            strategy,
            _subs: subs,
        };
        cx.notify();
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
                    PlaceholderField::Choice { options, selected } => {
                        options.get(*selected).cloned().unwrap_or_default()
                    }
                };
                values.insert(ph.name.clone(), val);
            }
        }
        values
    }

    fn submit_snippet_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let values = self.collect_snippet_form_values(cx);
        if let RightPaneMode::SnippetVariableForm {
            snippet, strategy, ..
        } = &self.right_mode
        {
            let expanded = expand_template(&snippet.body, &values, &self.builtin_context());
            backend::mark_snippet_used(snippet.id);
            backend::paste_text(expanded, *strategy, self.target_window.clone());
            cx.quit();
        }
    }

    fn open_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.category == CategoryTab::Snippets {
            return;
        }
        if self.category == CategoryTab::Files {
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
        let item_id = item.id;
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(initial));
        window.focus(&editor.focus_handle(cx), cx);
        self.right_mode = RightPaneMode::InlineTextEdit { item_id, editor };
        cx.notify();
    }

    fn open_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Folder (e.g. Work)")
                .default_value("General")
        });
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("Snippet title..."));
        let body_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Body (supports {{date}}, {{clipboard}}, {{name:default}}, {{env|dev|prod}})")
        });
        window.focus(&title_input.focus_handle(cx), cx);
        self.category = CategoryTab::Snippets;
        self.right_mode = RightPaneMode::NewSnippetForm {
            folder_input,
            title_input,
            body_input,
        };
        cx.notify();
    }

    fn save_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (folder, title, body) = match &self.right_mode {
            RightPaneMode::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
            } => (
                folder_input.read(cx).value().to_string(),
                title_input.read(cx).value().to_string(),
                body_input.read(cx).value().to_string(),
            ),
            _ => return,
        };
        if title.trim().is_empty() || body.trim().is_empty() {
            return;
        }
        let folder_opt = (!folder.trim().is_empty()).then_some(folder);
        if backend::upsert_snippet(folder_opt, title.trim().to_string(), body).is_some() {
            self.snippets = backend::reload_snippets();
            self.selected_idx = 0;
            self.exit_right_mode(window, cx);
        }
    }

    fn exit_right_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let len = self.visible_len();
        if len == 0 {
            return;
        }
        let idx = self.selected_idx.min(len - 1);
        self.activate_index(idx, strategy, window, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        let len = self.visible_len();
        if len > 0 {
            self.selected_idx = (self.selected_idx + 1) % len;
            cx.notify();
        }
    }

    fn select_prev(&mut self, _: &SelectPrev, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        let len = self.visible_len();
        if len > 0 {
            self.selected_idx = (self.selected_idx + len - 1) % len;
            cx.notify();
        }
    }

    fn next_category(&mut self, _: &NextCategory, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        self.category = self.category.next();
        self.selected_idx = 0;
        cx.notify();
    }

    fn prev_category(&mut self, _: &PrevCategory, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        self.category = self.category.prev();
        self.selected_idx = 0;
        cx.notify();
    }

    fn cycle_scope(&mut self, _: &CycleScope, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        self.scope = self.scope.next();
        self.selected_idx = 0;
        cx.notify();
    }

    fn toggle_pin(&mut self, _: &TogglePin, window: &mut Window, cx: &mut Context<Self>) {
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { item_id, editor } => {
                let id = *item_id;
                let text = editor.read(cx).value().to_string();
                if let Some(updated) = backend::update_history_text(id, text.clone())
                    && let Some(entry) = self.items.iter_mut().find(|i| i.id == id)
                {
                    *entry = updated;
                }
                backend::paste_text(text, PasteStrategy::Auto, self.target_window.clone());
                cx.quit();
                return;
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.target_window.clone(),
                    true,
                );
                cx.quit();
                return;
            }
            RightPaneMode::NewSnippetForm { .. } => {
                self.save_new_snippet_form(window, cx);
                return;
            }
            RightPaneMode::SnippetVariableForm { .. } => {
                self.submit_snippet_form(window, cx);
                return;
            }
            RightPaneMode::Preview => {}
        }

        if self.category == CategoryTab::Snippets {
            return;
        }
        let visible = self.visible_history();
        let Some(item) = visible
            .get(self.selected_idx.min(visible.len().saturating_sub(1)))
            .copied()
        else {
            return;
        };
        let id = item.id;
        if let Some(pinned) = backend::toggle_pin(id) {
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
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            return;
        }
        if self.category == CategoryTab::Snippets {
            let visible = self.visible_snippets();
            let Some(snip) = visible
                .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                .copied()
            else {
                return;
            };
            let id = snip.id;
            backend::delete_snippet(id);
            self.snippets.snippets.retain(|s| s.id != id);
        } else {
            let visible = self.visible_history();
            let Some(item) = visible
                .get(self.selected_idx.min(visible.len().saturating_sub(1)))
                .copied()
            else {
                return;
            };
            let id = item.id;
            backend::delete_history_item(id);
            self.items.retain(|i| i.id != id);
        }
        let new_len = self.visible_len();
        if new_len == 0 {
            self.selected_idx = 0;
        } else if self.selected_idx >= new_len {
            self.selected_idx = new_len - 1;
        }
        cx.notify();
    }

    fn edit_selected(&mut self, _: &EditSelected, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.open_inline_edit(window, cx);
        }
    }

    fn new_snippet_action(&mut self, _: &NewSnippet, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.open_new_snippet_form(window, cx);
        }
    }

    fn pick_color_action(&mut self, _: &PickColor, _window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
            backend::spawn_color_picker_and_reopen();
            cx.quit();
        }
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
                backend::paste_text(text, PasteStrategy::Auto, self.target_window.clone());
                cx.quit();
            }
            RightPaneMode::InlineImageEdit(state) => {
                let path = state.preview_path.to_string_lossy().to_string();
                backend::paste_image_file(
                    path,
                    PasteStrategy::Auto,
                    self.target_window.clone(),
                    false,
                );
                cx.quit();
            }
            RightPaneMode::SnippetVariableForm { .. } => {
                self.submit_snippet_form(window, cx);
            }
            RightPaneMode::NewSnippetForm { .. } => {
                self.save_new_snippet_form(window, cx);
            }
            RightPaneMode::Preview => {}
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
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.activate_selected(PasteStrategy::Auto, window, cx);
        }
    }

    fn copy_only_selected(
        &mut self,
        _: &CopyOnlySelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.activate_selected(PasteStrategy::CopyOnly, window, cx);
        }
    }

    fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.right_mode, RightPaneMode::Preview) {
            self.exit_right_mode(window, cx);
        } else {
            cx.quit();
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
        let prefix = hash.get(..2).unwrap_or("00");
        self.blobs_dir.join(prefix).join(hash)
    }

    fn render_right_pane(&self, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        match &self.right_mode {
            RightPaneMode::InlineTextEdit { item_id, editor } => {
                let id = *item_id;
                let editor_for_paste = editor.clone();
                let editor_for_save = editor.clone();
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
                                    .text_sm()
                                    .text_color(rgb(palette.accent))
                                    .child("Inline Edit"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child("Ctrl+Enter Paste · Ctrl+S Save & Paste · Esc Cancel"),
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
                            .justify_end()
                            .gap_2()
                            .text_xs()
                            .child(action_button("Cancel", false, palette, "edit-cancel").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.exit_right_mode(window, cx);
                                }),
                            ))
                            .child(
                                action_button("Save & Paste", false, palette, "edit-save-paste")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let text = editor_for_save.read(cx).value().to_string();
                                        if let Some(updated) =
                                            backend::update_history_text(id, text.clone())
                                            && let Some(e) =
                                                this.items.iter_mut().find(|i| i.id == id)
                                        {
                                            *e = updated;
                                        }
                                        backend::paste_text(
                                            text,
                                            PasteStrategy::Auto,
                                            this.target_window.clone(),
                                        );
                                        cx.quit();
                                    })),
                            )
                            .child(
                                action_button("Paste Edited", true, palette, "edit-paste").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let text = editor_for_paste.read(cx).value().to_string();
                                        backend::paste_text(
                                            text,
                                            PasteStrategy::Auto,
                                            this.target_window.clone(),
                                        );
                                        cx.quit();
                                    }),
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
                let dims_label = format!("{}x{}", state.width, state.height);
                let drag_rect = state.current_drag_rect();
                let accent_u32 = palette.accent;
                let preview_path_str = preview_path.to_string_lossy().to_string();
                let preview_path_str_save = preview_path_str.clone();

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
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .gap_1()
                                    .children(ImageEditTool::ALL.iter().copied().enumerate().map(
                                        |(ti, tool)| {
                                            let is_active = tool == active_tool;
                                            let (bg, fg) = if is_active {
                                                (rgb(palette.accent), rgb(palette.background))
                                            } else {
                                                (rgb(palette.background), rgb(palette.foreground))
                                            };
                                            div()
                                                .id(("img-tool", ti))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(bg)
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
                                                .child(tool.label())
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        action_button("75%", false, palette, "img-resize-75")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.push_op(ImageEditOp::ResizePercent(75));
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        action_button("50%", false, palette, "img-resize-50")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let RightPaneMode::InlineImageEdit(st) =
                                                    &mut this.right_mode
                                                {
                                                    st.push_op(ImageEditOp::ResizePercent(50));
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        action_button(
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
                                        action_button("Reset", false, palette, "img-reset")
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
                                        "Drag to apply {} · {dims_label}",
                                        active_tool.label()
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(
                                        action_button("Cancel", false, palette, "img-cancel")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.exit_right_mode(window, cx);
                                            })),
                                    )
                                    .child(
                                        action_button(
                                            "Save & Paste",
                                            false,
                                            palette,
                                            "img-save-paste",
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            backend::paste_image_file(
                                                preview_path_str_save.clone(),
                                                PasteStrategy::Auto,
                                                this.target_window.clone(),
                                                true,
                                            );
                                            cx.quit();
                                        })),
                                    )
                                    .child(
                                        action_button("Paste Edited", true, palette, "img-paste")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                backend::paste_image_file(
                                                    preview_path_str.clone(),
                                                    PasteStrategy::Auto,
                                                    this.target_window.clone(),
                                                    false,
                                                );
                                                cx.quit();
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
                ..
            } => {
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
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(palette.accent))
                                    .child(format!("Fill Variables · {}", snippet.title)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child("Enter Paste · Esc Back"),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap_2()
                            .children(placeholders.iter().zip(fields.iter()).enumerate().map(
                                |(idx, (ph, field))| match field {
                                    PlaceholderField::Text(ent) => div()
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
                                    PlaceholderField::Choice { options, selected } => div()
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(ph.name.clone()),
                                        )
                                        .child(
                                            div().h_flex().gap_1p5().children(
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
                                                            move |this, _, _, cx| {
                                                                if let RightPaneMode::SnippetVariableForm {
                                                                    fields,
                                                                    ..
                                                                } = &mut this.right_mode
                                                                    && let Some(
                                                                        PlaceholderField::Choice {
                                                                            selected,
                                                                            ..
                                                                        },
                                                                    ) = fields.get_mut(idx)
                                                                {
                                                                    *selected = opt_i;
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
                                    .child("Preview"),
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
                            .child(action_button("Back", false, palette, "var-back").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.exit_right_mode(window, cx);
                                }),
                            ))
                            .child(
                                action_button("Expand & Paste", true, palette, "var-submit")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_snippet_form(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            RightPaneMode::NewSnippetForm {
                folder_input,
                title_input,
                body_input,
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
                                .text_sm()
                                .text_color(rgb(palette.accent))
                                .child("New Snippet"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted))
                                .child("Ctrl+S Save · Esc Cancel"),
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
                            action_button("Cancel", false, palette, "new-snip-cancel").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.exit_right_mode(window, cx);
                                }),
                            ),
                        )
                        .child(
                            action_button("Save Snippet", true, palette, "new-snip-save").on_click(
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
                        return div()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(rgb(palette.muted))
                            .child("Press Ctrl+A or click + New to create a snippet.")
                            .into_any_element();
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
                                        .text_sm()
                                        .text_color(rgb(palette.accent))
                                        .child(snip.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(format!("{folder} · {} uses", snip.use_count)),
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
                                        .child("Expanded Preview"),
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
                        return div()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(rgb(palette.muted))
                            .child("No recent files found in ~/Downloads, ~/Desktop, or ~/Pictures.")
                            .into_any_element();
                    };
                    let uri_for_paste = file.file_uri.clone();
                    let path_for_copy = file.path.to_string_lossy().to_string();
                    let path_display = path_for_copy.clone();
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
                                        .text_sm()
                                        .text_color(rgb(palette.accent))
                                        .child(file.file_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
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
                                            format_relative_time(now, file.modified_ms)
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
                                    action_button("Copy Path (Shift+Enter)", false, palette, "file-copy-path")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            backend::paste_text(
                                                path_for_copy.clone(),
                                                PasteStrategy::CopyOnly,
                                                this.target_window.clone(),
                                            );
                                            cx.quit();
                                        })),
                                )
                                .child(
                                    action_button("Paste File (Enter)", true, palette, "file-paste-uri")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            backend::paste_file_uri(
                                                uri_for_paste.clone(),
                                                PasteStrategy::Auto,
                                                this.target_window.clone(),
                                            );
                                            cx.quit();
                                        })),
                                ),
                        )
                        .into_any_element();
                }

                let visible = self.visible_history();
                let idx = self.selected_idx.min(visible.len().saturating_sub(1));
                let Some(item) = visible.get(idx).copied() else {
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
                                        item.source_app.as_deref().unwrap_or("unknown"),
                                        item.use_count,
                                        format_bytes(item.byte_size)
                                    )),
                            ),
                    )
                    .children(parsed_color.clone().map(|color| {
                        let swatch = color.to_u32_rgb();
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
                                                    .text_color(rgb(palette.foreground))
                                                    .child(color.to_hex()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette.muted))
                                                    .child("Click any format below to paste"),
                                            ),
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
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        backend::paste_text(
                                            paste_val.clone(),
                                            PasteStrategy::Auto,
                                            this.target_window.clone(),
                                        );
                                        cx.quit();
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
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(palette.background))
                                    .child(
                                        img(path)
                                            .max_w_full()
                                            .max_h(px(300.0))
                                            .object_fit(ObjectFit::Contain),
                                    ),
                            )
                            .child(
                                div().h_flex().justify_end().text_xs().child(
                                    action_button(
                                        "Edit Image (Ctrl+E)",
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
                    .into_any_element()
            }
        }
    }
}

impl Render for KopipeWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible_len = self.visible_len();
        let selected_idx = self.selected_idx.min(visible_len.saturating_sub(1));
        let palette = self.palette.clone();
        let now = now_ms();

        let status_badge = match self.daemon_status {
            DaemonStatus::Live => rgb(palette.accent),
            DaemonStatus::Paused | DaemonStatus::Offline => rgb(palette.muted),
        };

        let target_app = self
            .target_window
            .as_ref()
            .map(|w| w.app_class.as_str())
            .filter(|s| !s.is_empty());
        let scope_label = self.scope.label(target_app, &self.hostname);
        let right_pane_content = self.render_right_pane(now, cx);

        let left_rows: Vec<AnyElement> = if self.category == CategoryTab::Snippets {
            self.visible_snippets()
                .iter()
                .take(12)
                .enumerate()
                .map(|(idx, snip)| {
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
                    let folder = self.folder_name_for(snip.folder_id).to_string();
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
                    div()
                        .id(("snip-row", idx))
                        .v_flex()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(row_bg)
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
                                        .flex_1()
                                        .overflow_hidden()
                                        .child(format!("{num_prefix}{}", snip.title)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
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
                })
                .collect()
        } else if self.category == CategoryTab::Files {
            self.visible_recent_files()
                .iter()
                .take(12)
                .enumerate()
                .map(|(idx, file)| {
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
                        format_relative_time(now, file.modified_ms),
                    );
                    div()
                        .id(("file-row", idx))
                        .v_flex()
                        .px_2()
                        .py_1p5()
                        .rounded_sm()
                        .bg(row_bg)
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
                                        .flex_1()
                                        .overflow_hidden()
                                        .child(format!("{num_prefix}{short_name}")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(if file.is_image { "Image" } else { "File" }),
                                ),
                        )
                        .child(div().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                })
                .collect()
        } else {
            self.visible_history()
                .iter()
                .take(12)
                .enumerate()
                .map(|(idx, item)| {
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
                    let color_dot = if item.kind == ContentKind::Color {
                        item.text_content
                            .as_deref()
                            .and_then(parse_color)
                            .map(|c| c.to_u32_rgb())
                    } else {
                        None
                    };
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
                                        .children(color_dot.map(|hex| {
                                            div()
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(rgb(palette.border))
                                                .bg(rgb(hex))
                                        }))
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
                        .child(div().text_xs().text_color(rgb(palette.muted)).child(meta))
                        .into_any_element()
                })
                .collect()
        };

        div()
            .key_context("KopipePopup")
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::quit_on_input_escape))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::next_category))
            .on_action(cx.listener(Self::prev_category))
            .on_action(cx.listener(Self::cycle_scope))
            .on_action(cx.listener(Self::toggle_pin))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::edit_selected))
            .on_action(cx.listener(Self::new_snippet_action))
            .on_action(cx.listener(Self::pick_color_action))
            .on_action(cx.listener(Self::paste_selected))
            .on_action(cx.listener(Self::copy_only_selected))
            .on_action(cx.listener(Self::confirm_edit_paste))
            .on_action(cx.listener(Self::save_edit_and_paste))
            .on_action(cx.listener(|this, _: &QuickPaste1, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(0, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste2, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(1, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste3, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(2, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste4, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(3, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste5, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(4, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste6, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(5, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste7, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(6, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste8, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(7, PasteStrategy::Auto, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickPaste9, window, cx| {
                if matches!(this.right_mode, RightPaneMode::Preview) {
                    this.activate_index(8, PasteStrategy::Auto, window, cx);
                }
            }))
            .v_flex()
            .size_full()
            .font_family(self.ui_font.clone())
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.foreground))
            .border_1()
            .border_color(rgb(palette.border))
            .p_3()
            .gap_2p5()
            // Top search bar + scope + status
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.search_input)))
                    .when(
                        self.category != CategoryTab::Snippets && self.category != CategoryTab::Files,
                        |el| {
                            el.child(
                                div()
                                    .id("scope-pill")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.surface))
                                    .text_color(if self.scope == SearchScope::Global {
                                        rgb(palette.muted)
                                    } else {
                                        rgb(palette.accent)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scope = this.scope.next();
                                        this.selected_idx = 0;
                                        cx.notify();
                                    }))
                                    .child(scope_label),
                            )
                        },
                    )
                    .when(self.category == CategoryTab::Colors, |el| {
                        el.child(
                            div()
                                .id("pick-color-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.accent))
                                .text_color(rgb(palette.background))
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(|_, _, _, cx| {
                                    backend::spawn_color_picker_and_reopen();
                                    cx.quit();
                                }))
                                .child("+ Pick Color"),
                        )
                    })
                    .when(self.category == CategoryTab::Snippets, |el| {
                        el.child(
                            div()
                                .id("new-snippet-btn")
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
                                .child("+ New"),
                        )
                    })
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
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.category = tab;
                                this.selected_idx = 0;
                                if !matches!(this.right_mode, RightPaneMode::Preview) {
                                    this.exit_right_mode(window, cx);
                                } else {
                                    cx.notify();
                                }
                            }))
                            .when(tab == CategoryTab::Pinned, |el| el.child(pin_icon(fg)))
                            .child(tab.label())
                    })),
            )
            // Main 2-pane area (full-width in inline image edit mode for comfortable editing)
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .when(
                        !matches!(self.right_mode, RightPaneMode::InlineImageEdit(_)),
                        |el| {
                            el.child(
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
                                        let msg = if self.category == CategoryTab::Snippets {
                                            "No snippets yet. Press Ctrl+A to add one."
                                        } else if self.items.is_empty()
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
                                    .children(left_rows),
                            )
                        },
                    )
                    // Right preview / edit / variable pane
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
                            .overflow_hidden()
                            .child(right_pane_content),
                    ),
            )
            // Footer shortcut hints
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(palette.muted))
                    .child("Enter Paste · Ctrl+E Edit · Ctrl+K Color · Ctrl+F Scope · Ctrl+A Snippet · Ctrl+S Pin · Tab Tab · Esc Close")
                    .child(format!("{visible_len} items")),
            )
    }
}

fn action_button(label: &str, primary: bool, palette: &ThemePalette, id: &'static str) -> Stateful<Div> {
    let (bg, fg) = if primary {
        (rgb(palette.accent), rgb(palette.background))
    } else {
        (rgb(palette.background), rgb(palette.foreground))
    };
    div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg)
        .text_color(fg)
        .cursor_pointer()
        .child(label.to_string())
}

pub fn run_ui(target_window: Option<WindowContext>, initial_tab: CategoryTab) {
    let palette = kopipe_platform_linux::load_omarchy_theme();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            configure_system_fonts(cx);
            cx.bind_keys([
                KeyBinding::new("escape", Quit, Some("KopipePopup")),
                KeyBinding::new("ctrl-n", SelectNext, Some("KopipePopup")),
                KeyBinding::new("down", SelectNext, Some("KopipePopup")),
                KeyBinding::new("ctrl-p", SelectPrev, Some("KopipePopup")),
                KeyBinding::new("up", SelectPrev, Some("KopipePopup")),
                KeyBinding::new("tab", NextCategory, Some("KopipePopup")),
                KeyBinding::new("shift-tab", PrevCategory, Some("KopipePopup")),
                KeyBinding::new("ctrl-f", CycleScope, Some("KopipePopup")),
                KeyBinding::new("ctrl-s", TogglePin, Some("KopipePopup")),
                KeyBinding::new("ctrl-d", DeleteSelected, Some("KopipePopup")),
                KeyBinding::new("ctrl-e", EditSelected, Some("KopipePopup")),
                KeyBinding::new("ctrl-a", NewSnippet, Some("KopipePopup")),
                KeyBinding::new("ctrl-k", PickColor, Some("KopipePopup")),
                KeyBinding::new("ctrl-enter", ConfirmEditPaste, Some("KopipePopup")),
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
                    size(px(920.0), px(600.0)),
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
                cx.new(|cx| {
                    KopipeWindow::new(palette.clone(), target_window.clone(), initial_tab, window, cx)
                })
            });

            cx.spawn(async move |cx| {
                if open_task.await.is_err() {
                    let _ = cx.update(|cx| {
                        let fallback_options = WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                None,
                                size(px(920.0), px(600.0)),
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
                                    initial_tab,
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

fn configure_system_fonts(cx: &mut App) {
    let available = cx.text_system().all_font_names();
    if available.is_empty() {
        return;
    }

    let ui_font = pick_installed_font(
        &available,
        fc_match_family("sans-serif").as_deref(),
        &[
            "Inter",
            "Noto Sans CJK JP",
            "Noto Sans",
            "Liberation Sans",
            "DejaVu Sans",
        ],
    );
    let mono_font = pick_installed_font(
        &available,
        fc_match_family("monospace").as_deref(),
        &[
            "JetBrainsMono Nerd Font",
            "JetBrains Mono",
            "OpenMono Nerd",
            "CaskaydiaMono Nerd Font",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
        ],
    );

    let theme = Theme::global_mut(cx);
    if let Some(font) = ui_font {
        theme.font_family = font.into();
    }
    if let Some(font) = mono_font {
        theme.mono_font_family = font.into();
    }
}

fn fc_match_family(pattern: &str) -> Option<String> {
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{family}", pattern])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let first = raw.split(',').next()?.trim();
    (!first.is_empty()).then(|| first.to_string())
}

fn pick_installed_font(
    available: &[String],
    preferred: Option<&str>,
    fallbacks: &[&str],
) -> Option<String> {
    if let Some(pref) = preferred
        && let Some(found) = available.iter().find(|f| f.eq_ignore_ascii_case(pref))
    {
        return Some(found.clone());
    }
    for cand in fallbacks {
        if let Some(found) = available.iter().find(|f| f.eq_ignore_ascii_case(cand)) {
            return Some(found.clone());
        }
    }
    available.first().cloned()
}

pub fn filter_history_items<'a>(
    items: &'a [HistoryItem],
    category: CategoryTab,
    query: &str,
    app_filter: Option<&str>,
    host_filter: Option<&str>,
) -> Vec<&'a HistoryItem> {
    let matcher = KopipeMatcher::new(query);
    let mut filtered: Vec<&HistoryItem> = items
        .iter()
        .filter(|item| {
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
        .collect();
    if !matcher.is_empty() {
        filtered.sort_by_key(|item| std::cmp::Reverse(matcher.score_item(item)));
    }
    filtered
}

pub fn filter_snippets<'a>(bundle: &'a SnippetBundle, query: &str) -> Vec<&'a Snippet> {
    let matcher = KopipeMatcher::new(query);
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
    let matcher = KopipeMatcher::new(query);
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
        assert_eq!(format_relative_time(100_000, 95_000), "just now");
        assert_eq!(format_relative_time(100_000, 40_000), "1m ago");
    }
}
