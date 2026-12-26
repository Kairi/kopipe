//! Snippet folders: the chips above the list, and the prompt that names a folder or
//! picks one to move snippets to.
use super::*;
use crate::command_palette::{PaletteCommand, PaletteCommandId};
use crate::selection::Picked;
use kopipe_core::{FolderEdit, SnippetFolder};

/// Which snippets the tab lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum FolderFilter {
    #[default]
    All,
    Folder(Ulid),
    Unfiled,
}

/// What a typed or chosen folder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderPrompt {
    New,
    Rename(Ulid),
    Move,
}

impl FolderPrompt {
    pub(crate) fn title(self, t: i18n::L10n) -> &'static str {
        match self {
            Self::New => t.pick("New folder", "新しいフォルダー", "新建文件夹", "새 폴더"),
            Self::Rename(_) => t.pick("Rename folder", "フォルダー名を変更", "重命名文件夹", "폴더 이름 바꾸기"),
            Self::Move => t.pick("Move to folder", "フォルダーへ移動", "移动到文件夹", "폴더로 이동"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderStep {
    Ask(FolderPrompt),
    /// Uses the typed name.
    Name(FolderPrompt),
    MoveTo(Option<Ulid>),
    Delete(Ulid),
}

fn folder_color(folder: &SnippetFolder) -> Rgba {
    const COLORS: [u32; 8] = [0x3B82F6, 0x22C55E, 0xF59E0B, 0xEF4444, 0xA855F7, 0x06B6D4, 0xEC4899, 0x84CC16];
    rgb(COLORS[folder.sort_order.rem_euclid(COLORS.len() as i32) as usize])
}

fn dot(folder: &SnippetFolder) -> Div {
    div().flex_shrink_0().size(rems(0.55)).rounded_full().bg(folder_color(folder))
}

fn unfiled_label(t: i18n::L10n) -> &'static str {
    t.pick("Unfiled", "未分類", "未分类", "미분류")
}

fn delete_label(t: i18n::L10n) -> &'static str {
    t.pick("Delete folder, keep snippets", "フォルダーを削除（中身は残す）", "删除文件夹（保留片段）", "폴더 삭제(스니펫 유지)")
}

impl KopipeWindow {
    fn folder(&self, id: Ulid) -> Option<&SnippetFolder> {
        self.snippets.folders.iter().find(|folder| folder.id == id)
    }

    /// The same rule as in the store.
    fn folder_named(&self, name: &str) -> Option<&SnippetFolder> {
        self.snippets.folders.iter().find(|folder| folder.name.eq_ignore_ascii_case(name))
    }

    pub(super) fn folder_of(&self, snippet: &Snippet) -> Option<&SnippetFolder> {
        self.folder(snippet.folder_id?)
    }

    /// The folder that a new snippet starts in.
    pub(super) fn open_folder_name(&self) -> String {
        match self.folder_filter() {
            FolderFilter::Folder(id) => self.folder(id).map(|folder| folder.name.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn folder_filters(&self) -> Vec<FolderFilter> {
        if self.snippets.folders.is_empty() {
            return vec![FolderFilter::All];
        }
        let unfiled = self.snippets.snippets.iter().any(|snippet| self.folder_of(snippet).is_none());
        std::iter::once(FolderFilter::All)
            .chain(self.snippets.folders.iter().map(|folder| FolderFilter::Folder(folder.id)))
            .chain(unfiled.then_some(FolderFilter::Unfiled))
            .collect()
    }

    /// The filter in effect. One that is gone from the chips shows everything again.
    fn folder_filter(&self) -> FolderFilter {
        if self.folder_filters().contains(&self.folder_filter) { self.folder_filter } else { FolderFilter::All }
    }

    pub(super) fn visible_snippets(&self) -> Vec<&Snippet> {
        let mut rows = filter_snippets(&self.snippets, &self.query, self.config.features.romaji_search);
        match self.folder_filter() {
            FolderFilter::All => {}
            FolderFilter::Folder(id) => rows.retain(|snippet| snippet.folder_id == Some(id)),
            FolderFilter::Unfiled => rows.retain(|snippet| self.folder_of(snippet).is_none()),
        }
        rows
    }

    pub(super) fn show_folder(&mut self, filter: FolderFilter, cx: &mut Context<Self>) {
        self.folder_filter = filter;
        self.reset_search_selection();
        self.scroll_list_to_selected();
        if let Some(chip) = self.folder_filters().iter().position(|known| *known == filter) {
            self.folder_scroll.scroll_to_item(chip);
        }
        cx.notify();
    }

    pub(super) fn step_folder(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_search_input(window, cx);
        // The arrows move the text cursor once there is text.
        if self.category != CategoryTab::Snippets
            || !self.is_browsing()
            || !self.query.is_empty()
            || self.search_input.read(cx).is_composing()
        {
            return cx.propagate();
        }
        let filters = self.folder_filters();
        let current = filters.iter().position(|filter| *filter == self.folder_filter()).unwrap_or_default();
        let next = (current as isize + step).rem_euclid(filters.len() as isize) as usize;
        self.show_folder(filters[next], cx);
    }

    pub(super) fn move_to_folder(&mut self, _: &MoveToFolder, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_browsing() {
            self.ask_folder(FolderPrompt::Move, window, cx);
        }
    }

    fn target_snippets(&self) -> Vec<Ulid> {
        self.targets()
            .iter()
            .filter_map(|row| match row {
                Picked::Snippet(snippet) => Some(snippet.id),
                _ => None,
            })
            .collect()
    }

    pub(super) fn ask_folder(&mut self, prompt: FolderPrompt, window: &mut Window, cx: &mut Context<Self>) {
        let name = match prompt {
            FolderPrompt::Move if self.target_snippets().is_empty() => return,
            FolderPrompt::Rename(id) => self.folder(id).map(|folder| folder.name.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        self.open_palette(Some(prompt), name, window, cx);
    }

    pub(crate) fn folder_prompt_title(&self, prompt: FolderPrompt) -> String {
        let title = prompt.title(self.l10n());
        match prompt {
            FolderPrompt::Move => format!("{title} ({})", self.target_snippets().len()),
            _ => title.into(),
        }
    }

    pub(crate) fn folder_prompt_hint(&self, prompt: FolderPrompt, typed: &str) -> &'static str {
        let t = self.l10n();
        if self.folder_named(typed.trim()).is_some() {
            return t.pick(
                "A folder with this name already exists",
                "同じ名前のフォルダーがあります",
                "已有同名文件夹",
                "같은 이름의 폴더가 있습니다",
            );
        }
        match prompt {
            FolderPrompt::Move => t.pick(
                "Type a name to make a folder",
                "名前を入力すると新しいフォルダーを作れます",
                "输入名称即可新建文件夹",
                "이름을 입력하면 새 폴더를 만듭니다",
            ),
            _ => t.pick("Type a folder name", "フォルダー名を入力してください", "请输入文件夹名称", "폴더 이름을 입력하세요"),
        }
    }

    /// The choices for what has been typed so far.
    pub(crate) fn folder_choices(&self, prompt: FolderPrompt, typed: &str) -> Vec<PaletteCommand> {
        let t = self.l10n();
        let typed = typed.trim();
        let choice = |step, title| PaletteCommand {
            id: PaletteCommandId::Folder(step),
            category: "",
            title,
            keywords: "",
            shortcut: "",
        };
        let mut choices = Vec::new();
        if prompt == FolderPrompt::Move {
            let matcher = KopipeMatcher::with_romaji(typed, self.config.features.romaji_search);
            let folders = self.snippets.folders.iter().filter(|folder| matcher.matches_text(&folder.name));
            choices.extend(folders.map(|folder| choice(FolderStep::MoveTo(Some(folder.id)), folder.name.clone())));
            if typed.is_empty() && !self.snippets.folders.is_empty() {
                choices.push(choice(FolderStep::MoveTo(None), unfiled_label(t).into()));
            }
        }
        let own_name = |folder: &SnippetFolder| prompt == FolderPrompt::Rename(folder.id);
        if !typed.is_empty() && self.folder_named(typed).is_none_or(own_name) {
            let title = match prompt {
                FolderPrompt::Rename(_) => t.pick("Rename to", "この名前に変更:", "重命名为", "이 이름으로 바꾸기:"),
                _ => t.pick("Create folder", "フォルダーを作成:", "新建文件夹", "폴더 만들기:"),
            };
            choices.push(choice(FolderStep::Name(prompt), format!("{title} {typed}")));
        }
        choices
    }

    /// Folder entries of the command palette.
    pub(crate) fn folder_commands(&self) -> Vec<PaletteCommand> {
        if self.category != CategoryTab::Snippets || !matches!(self.right_mode, RightPaneMode::Preview) {
            return Vec::new();
        }
        let t = self.l10n();
        let command = |step, title: String, shortcut| PaletteCommand {
            id: PaletteCommandId::Folder(step),
            category: "Folder",
            title,
            keywords: "snippet folder move new rename delete スニペット フォルダ フォルダー 移動 作成 名前 削除",
            shortcut,
        };
        let mut commands = Vec::new();
        if self.visible_len() > 0 {
            commands.push(command(
                FolderStep::Ask(FolderPrompt::Move),
                self.folder_prompt_title(FolderPrompt::Move),
                "Ctrl+M",
            ));
        }
        commands.push(command(FolderStep::Ask(FolderPrompt::New), self.folder_prompt_title(FolderPrompt::New), ""));
        if let FolderFilter::Folder(id) = self.folder_filter()
            && let Some(folder) = self.folder(id)
        {
            let rename = FolderPrompt::Rename(id);
            commands.extend([
                command(FolderStep::Ask(rename), format!("{}: {}", rename.title(t), folder.name), ""),
                command(FolderStep::Delete(id), format!("{}: {}", delete_label(t), folder.name), ""),
            ]);
        }
        commands
    }

    pub(crate) fn run_folder_step(&mut self, step: FolderStep, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.l10n();
        match step {
            FolderStep::Ask(prompt) => self.ask_folder(prompt, window, cx),
            FolderStep::MoveTo(id) => self.move_snippets(id.and_then(|id| self.folder(id)).map(|f| f.name.clone()), cx),
            FolderStep::Name(FolderPrompt::Move) => self.move_snippets(Some(typed), cx),
            FolderStep::Name(FolderPrompt::New) => {
                if self.edit_folders(FolderEdit::Create { name: typed.clone() }, cx)
                    && let Some(id) = self.folder_named(&typed).map(|folder| folder.id)
                {
                    self.show_folder(FolderFilter::Folder(id), cx);
                }
            }
            FolderStep::Name(FolderPrompt::Rename(id)) => {
                self.edit_folders(FolderEdit::Rename { id, name: typed }, cx);
            }
            FolderStep::Delete(id) => {
                if self.edit_folders(FolderEdit::Delete { id }, cx) {
                    let done = t.pick(
                        "Folder deleted, snippets kept",
                        "フォルダーを削除しました（中身は残っています）",
                        "已删除文件夹（片段已保留）",
                        "폴더를 삭제했습니다(스니펫은 유지)",
                    );
                    self.show_toast_with_undo(done.into(), Some(Undo::Folder(id)), cx);
                }
            }
        }
    }

    fn move_snippets(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        let snippets = self.target_snippets();
        let count = snippets.len();
        let place = folder.clone().unwrap_or_else(|| unfiled_label(self.l10n()).into());
        if count > 0 && self.edit_folders(FolderEdit::Move { snippets, folder }, cx) {
            self.picked.clear();
            let moved = self.l10n().pick("Moved to", "移動しました:", "已移动到", "이동했습니다:");
            self.show_toast(format!("{moved} {place} ({count})"), cx);
        }
    }

    pub(super) fn restore_folder(&mut self, id: Ulid, cx: &mut Context<Self>) {
        if self.edit_folders(FolderEdit::Restore { id }, cx) {
            self.show_toast(
                self.l10n().pick("Folder restored", "フォルダーを元に戻しました", "已恢复文件夹", "폴더를 복원했습니다"),
                cx,
            );
        }
    }

    fn edit_folders(&mut self, edit: FolderEdit, cx: &mut Context<Self>) -> bool {
        let Some(bundle) = backend::edit_folders(edit) else {
            self.show_toast(
                self.l10n().pick(
                    "Could not change the folder",
                    "フォルダーを変更できませんでした",
                    "无法更改文件夹",
                    "폴더를 변경하지 못했습니다",
                ),
                cx,
            );
            return false;
        };
        let cursor = self.visible_snippets().get(self.selected_idx).map(|snippet| snippet.id);
        self.snippets = bundle;
        if let Some(row) = self.visible_snippets().iter().position(|snippet| Some(snippet.id) == cursor) {
            self.selected_idx = row;
        }
        self.clamp_after_removal(cx);
        true
    }

    /// The color of a folder that the prompt lists.
    pub(crate) fn choice_color(&self, id: PaletteCommandId) -> Option<Rgba> {
        match id {
            PaletteCommandId::Folder(FolderStep::MoveTo(Some(id))) => self.folder(id).map(folder_color),
            _ => None,
        }
    }

    /// Marks a row with its folder.
    pub(super) fn folder_tag(&self, snippet: &Snippet) -> Option<Div> {
        let folder = self.folder_of(snippet)?;
        Some(
            div()
                .h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(rgb(self.palette.muted))
                .child(dot(folder))
                .child(div().max_w(rems(9.)).truncate().child(folder.name.clone())),
        )
    }

    fn folder_chip(&self, id: impl Into<ElementId>, folder: Option<&SnippetFolder>, label: String, active: bool) -> Stateful<Div> {
        let p = &self.palette;
        let hover = hex_alpha(p.selection_bg, 0.60);
        div()
            .id(id)
            .h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_0p5()
            .rounded_full()
            .border_1()
            .border_color(if active { rgb(p.accent) } else { transparent_black().into() })
            .bg(rgb(if active { p.selection_bg } else { p.surface }))
            .text_color(rgb(if active { p.selection_fg } else { p.foreground }))
            .text_xs()
            .cursor_pointer()
            .when(!active, |el| el.hover(move |s| s.bg(hover)))
            .children(folder.map(dot))
            .child(div().max_w(rems(12.)).truncate().child(label))
    }

    /// Existing folders to choose from in the form for a new snippet.
    pub(super) fn folder_suggestions(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> Option<Div> {
        let folders = &self.snippets.folders;
        let typed = input.read(cx).value();
        (!folders.is_empty()).then(|| {
            div().h_flex().flex_shrink_0().flex_wrap().gap_1p5().max_h(rems(4.)).overflow_hidden().children(
                folders.iter().enumerate().map(|(i, folder)| {
                    let input = input.clone();
                    let name = folder.name.clone();
                    let active = folder.name.eq_ignore_ascii_case(typed.trim());
                    self.folder_chip(("folder-suggestion", i), Some(folder), name.clone(), active)
                        .test_support()
                        .on_click(cx.listener(move |_, _, window, cx| {
                            let name = if active { String::new() } else { name.clone() };
                            input.update(cx, |input, cx| input.set_value(name, window, cx));
                            cx.notify();
                        }))
                }),
            )
        })
    }

    pub(super) fn folder_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let empty = self.snippets.snippets.is_empty() && self.snippets.folders.is_empty();
        if self.category != CategoryTab::Snippets || empty {
            return None;
        }
        let p = &self.palette;
        let t = self.l10n();
        let active = self.folder_filter();
        let chips = self.folder_filters().into_iter().enumerate().map(|(i, filter)| {
            let folder = match filter {
                FolderFilter::Folder(id) => self.folder(id),
                _ => None,
            };
            let label = match filter {
                FolderFilter::All => t.pick("All", "すべて", "全部", "전체").into(),
                FolderFilter::Unfiled => unfiled_label(t).into(),
                FolderFilter::Folder(_) => folder.map(|folder| folder.name.clone()).unwrap_or_default(),
            };
            self.folder_chip(("folder-chip", i), folder, label, filter == active).test_support().on_click(
                cx.listener(move |this, _, window, cx| {
                    this.show_folder(filter, cx);
                    window.focus(&this.search_input.focus_handle(cx), cx);
                }),
            )
        });
        let button = |icon, tip, id, step| {
            action_button_with_icon(icon, "", false, p, id)
                .flex_shrink_0()
                .px_1p5()
                .test_support()
                .tooltip(make_tooltip(tip))
                .on_click(cx.listener(move |this, _, window, cx| this.run_folder_step(step, String::new(), window, cx)))
        };
        let edit = match active {
            FolderFilter::Folder(id) => {
                let rename = FolderPrompt::Rename(id);
                Some([
                    button(icons::PENCIL, rename.title(t), "rename-folder", FolderStep::Ask(rename)),
                    button(icons::TRASH, delete_label(t), "delete-folder", FolderStep::Delete(id)),
                ])
            }
            _ => None,
        };
        Some(
            div()
                .id("folder-bar")
                .test_support()
                .h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .text_xs()
                .child(
                    div()
                        .id("folder-chips")
                        .h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .overflow_x_scroll()
                        .track_scroll(&self.folder_scroll)
                        .children(chips),
                )
                .when(!self.snippets.folders.is_empty() && self.query.is_empty(), |el| {
                    el.child(div().flex_shrink_0().text_color(rgb(p.muted)).child("← →"))
                })
                .children(edit.into_iter().flatten())
                .child(button(
                    icons::PLUS,
                    FolderPrompt::New.title(t),
                    "new-folder",
                    FolderStep::Ask(FolderPrompt::New),
                ))
                .into_any_element(),
        )
    }
}
