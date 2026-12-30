//! Snippet folders: the chips above the list, and the prompt that names a folder or
//! picks one to move snippets to.
use super::*;
use crate::command_palette::{PaletteCommand, PaletteCommandId};
use kopipe_app::{FolderFilter, Picked};
use kopipe_core::{FolderEdit, SnippetFolder};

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
    pub(super) fn show_folder(&mut self, filter: FolderFilter, cx: &mut Context<Self>) {
        self.app.show_folder(filter);
        self.show_folder_chip(cx);
    }

    fn show_folder_chip(&mut self, cx: &mut Context<Self>) {
        let shown = self.app.folder_filter();
        if let Some(chip) = self.app.folder_filters().iter().position(|known| *known == shown) {
            self.folder_scroll.scroll_to_item(chip);
        }
        self.settle(cx);
    }

    pub(super) fn step_folder(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_search_input(window, cx);
        if !self.app.can_step_folder() || !self.is_browsing() || self.search_input.read(cx).is_composing() {
            return cx.propagate();
        }
        self.app.step_folder(step);
        self.show_folder_chip(cx);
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
            FolderPrompt::Rename(id) => self.app.folder(id).map(|folder| folder.name.clone()).unwrap_or_default(),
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
        if self.app.folder_named(typed.trim()).is_some() {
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
            shortcut: "".into(),
        };
        let mut choices = Vec::new();
        let unfiled_name = unfiled_label(t);
        if prompt == FolderPrompt::Move {
            let matcher = KopipeMatcher::with_romaji(typed, self.app.config.features.romaji_search);
            let folders = self.app.snippets.folders.iter().filter(|folder| matcher.matches_text(&folder.name));
            choices.extend(folders.map(|folder| choice(FolderStep::MoveTo(Some(folder.id)), folder.name.clone())));
            let matches_unfiled = typed.is_empty()
                || matcher.matches_text(unfiled_name)
                || matcher.matches_text("Unfiled");
            if matches_unfiled && !self.app.snippets.folders.is_empty() {
                choices.push(choice(FolderStep::MoveTo(None), unfiled_name.into()));
            }
        }
        let matches_unfiled_exact = prompt == FolderPrompt::Move
            && (typed.eq_ignore_ascii_case("Unfiled") || typed.eq_ignore_ascii_case(unfiled_name));
        let unchanged_rename = matches!(prompt, FolderPrompt::Rename(id) if self.app.folder(id).is_some_and(|f| f.name == typed));
        let own_name = |folder: &SnippetFolder| prompt == FolderPrompt::Rename(folder.id);
        if !typed.is_empty()
            && !matches_unfiled_exact
            && !unchanged_rename
            && self.app.folder_named(typed).is_none_or(own_name)
        {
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
        if self.app.category != CategoryTab::Snippets || !matches!(self.right_mode, RightPaneMode::Preview) {
            return Vec::new();
        }
        let t = self.l10n();
        let folder_cat = t.pick("Folder", "フォルダー", "文件夹", "폴더");
        let command = |step, title: String, shortcut: &'static str| PaletteCommand {
            id: PaletteCommandId::Folder(step),
            category: folder_cat,
            title,
            keywords: "snippet folder move new rename delete スニペット フォルダ フォルダー 移動 作成 名前 削除",
            shortcut: shortcut.into(),
        };
        let mut commands = Vec::new();
        if self.app.visible_len() > 0 {
            commands.push(command(
                FolderStep::Ask(FolderPrompt::Move),
                self.folder_prompt_title(FolderPrompt::Move),
                "Ctrl+M",
            ));
        }
        commands.push(command(FolderStep::Ask(FolderPrompt::New), self.folder_prompt_title(FolderPrompt::New), ""));
        if let FolderFilter::Folder(id) = self.app.folder_filter()
            && let Some(folder) = self.app.folder(id)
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
            FolderStep::MoveTo(id) => self.move_snippets(id.and_then(|id| self.app.folder(id)).map(|f| f.name.clone()), cx),
            FolderStep::Name(FolderPrompt::Move) => self.move_snippets(Some(typed), cx),
            FolderStep::Name(FolderPrompt::New) => {
                if self.edit_folders(FolderEdit::Create { name: typed.clone() }, cx)
                    && let Some(id) = self.app.folder_named(&typed).map(|folder| folder.id)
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
            self.app.clear_picks();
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
        let done = self.app.edit_folders(edit);
        if done {
            self.settle(cx);
        } else {
            self.show_toast(
                self.l10n().pick(
                    "Could not change the folder",
                    "フォルダーを変更できませんでした",
                    "无法更改文件夹",
                    "폴더를 변경하지 못했습니다",
                ),
                cx,
            );
        }
        done
    }

    /// The color of a folder that the prompt lists.
    pub(crate) fn choice_color(&self, id: PaletteCommandId) -> Option<Rgba> {
        match id {
            PaletteCommandId::Folder(FolderStep::MoveTo(Some(id))) => self.app.folder(id).map(folder_color),
            _ => None,
        }
    }

    pub(super) fn keyword_tag(&self, snippet: &Snippet) -> Option<Div> {
        let keyword = kopipe_core::snippet_keyword(snippet.shortcut_keyword.as_deref()?)?;
        Some(div().max_w(rems(7.)).truncate().text_xs().px_1().rounded_sm()
            .bg(self.inner_alpha()).text_color(rgb(self.palette.accent)).child(format!(";{keyword}")))
    }

    /// Marks a row with its folder.
    pub(super) fn folder_tag(&self, snippet: &Snippet) -> Option<Div> {
        let folder = self.app.folder_of(snippet)?;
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
    pub(super) fn folder_suggestions(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let folders = &self.app.snippets.folders;
        let typed = input.read(cx).value();
        (!folders.is_empty()).then(|| {
            div().id("folder-suggestions").h_flex().flex_shrink_0().flex_wrap().gap_1p5().max_h(rems(4.5)).overflow_y_scroll().children(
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
        let empty = self.app.snippets.snippets.is_empty() && self.app.snippets.folders.is_empty();
        if self.app.category != CategoryTab::Snippets || empty {
            return None;
        }
        let p = &self.palette;
        let t = self.l10n();
        let active = self.app.folder_filter();
        let chips = self.app.folder_filters().into_iter().enumerate().map(|(i, filter)| {
            let folder = match filter {
                FolderFilter::Folder(id) => self.app.folder(id),
                _ => None,
            };
            let count = match filter {
                FolderFilter::All => self.app.snippets.snippets.len(),
                FolderFilter::Unfiled => self.app.snippets.snippets.iter().filter(|s| s.folder_id.is_none()).count(),
                FolderFilter::Folder(id) => self.app.snippets.snippets.iter().filter(|s| s.folder_id == Some(id)).count(),
            };
            let base = match filter {
                FolderFilter::All => t.pick("All", "すべて", "全部", "전체").to_string(),
                FolderFilter::Unfiled => unfiled_label(t).to_string(),
                FolderFilter::Folder(_) => folder.map(|folder| folder.name.clone()).unwrap_or_default(),
            };
            let label = format!("{base} ({count})");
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
                .when(!self.app.snippets.folders.is_empty() && self.app.query.is_empty(), |el| {
                    el.child(chrome::kbd_chip("← →", false, p))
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
