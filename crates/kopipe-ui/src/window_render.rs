use crate::{
    ImageRedo, ImageTextReady, ImageToolArrow, ImageToolCrop, ImageToolHighlight, ImageToolMosaic,
    ImageToolText, ImageUndo, InsertFromHistory, KopipeWindow, NewSnippet, NextFolder,
    OpenCommandPalette, OpenExternalEditor, OpenReaderView, PageDown, PageUp, PrevFolder,
    QuickPaste1, QuickPaste2, QuickPaste3, QuickPaste4, QuickPaste5, QuickPaste6, QuickPaste7,
    QuickPaste8, QuickPaste9, RightPaneMode, SaveOnly, SaveToFile, SelectQuery, SettingsActivate,
    SettingsFocusSearch, SettingsStepNext, SettingsStepPrev, UndoDelete, apply_font_size_to_window,
    emacs, hex_alpha, icons, image_editor::ImageEditTool, motion, render_empty_state, simple_view,
};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{CategoryTab, ListRows};
use kopipe_store::now_ms;

impl Render for KopipeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if (f32::from(window.rem_size()) - self.preview_font_size).abs() > 0.05 {
            apply_font_size_to_window(self.preview_font_size, window, cx);
        }
        let waiting_for_resize = self.settle_pending_resize(window, cx);
        let view_opacity = self.view_opacity(window, cx);
        if let Some(picker) = &self.insert_picker {
            let root = self.render_insert(picker, window, cx);
            let help = self.keybind_overlay_open.then(|| self.insert_help());
            return self.with_keybind_help(root, help, window, cx);
        }
        if let Some(bundles) = &self.bundle_view {
            let help = self.keybind_overlay_open.then(|| bundles.read(cx).keyboard_help(window, cx));
            let root = div()
                .size_full()
                .bg(self.bg_alpha())
                .font(Font {
                    family: self.ui_font.clone(),
                    fallbacks: Some(self.ui_font_fallbacks()),
                    ..Font::default()
                })
                .child(
                    div()
                        .size_full()
                        .opacity(if waiting_for_resize { 0.0 } else { view_opacity })
                        .child(bundles.clone()),
                );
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
        // While waiting for an asynchronous compositor resize, compute responsive breakpoints
        // from the target size so intermediate frames never thrash into narrow-mode layout.
        let (width, height) = self.pending_resize.map_or(
            (f32::from(viewport.width), f32::from(viewport.height)),
            |pending| pending.target,
        );
        let width_rem = width / self.preview_font_size;
        let compact_toolbar = width_rem < 58.;
        let tight_toolbar = width_rem < 50.;
        let compact_preview = tight_toolbar || height < self.preview_font_size * 30.;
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

        let use_virtual_list = visible_len > kopipe_app::STATIC_ROWS;
        let left_rows = self.build_left_rows(rows, now, alt_held, cx);
        let search_bar = self.render_search_bar(
            simple,
            visible_len,
            compact_toolbar,
            tight_toolbar,
            hover_btn_bg,
            cx,
        );
        let approval_banner = self.render_secret_approval_banner(cx);

        let mut body_sections: Vec<AnyElement> = Vec::with_capacity(5);
        if self.onboarding.is_some() {
            if let Some(banner) = approval_banner {
                body_sections.push(banner);
            }
            body_sections.push(self.render_onboarding_view(cx));
        } else if self.settings_open {
            if let Some(banner) = approval_banner {
                body_sections.push(banner);
            }
            body_sections.push(self.render_settings_view(cx));
        } else {
            let category_tabs = (!simple).then(|| self.category_tabs(width, alt_held, cx).into_any_element());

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
                                let (icon, msg, loading): (&'static str, SharedString, bool) = match self.app.category {
                                    CategoryTab::Trash if matches!(self.app.trash_load, kopipe_app::Load::Failed) => {
                                        (icons::TRASH, t.pick("Could not load Bin", "ゴミ箱を読み込めませんでした", "无法加载回收站", "휴지통을 불러오지 못했습니다").into(), false)
                                    }
                                    CategoryTab::Trash if !matches!(self.app.trash_load, kopipe_app::Load::Ready) => {
                                        (icons::SYNC, t.pick("Loading Bin…", "ゴミ箱を読み込み中…", "正在加载回收站…", "휴지통을 불러오는 중…").into(), true)
                                    }
                                    _ if self.app.history_pending() => {
                                        (icons::SYNC, t.searching().into(), true)
                                    }
                                    CategoryTab::Files if !self.app.files_loaded => {
                                        (icons::SYNC, t.loading_files().into(), true)
                                    }
                                    CategoryTab::Shell if !self.app.shell_loaded => {
                                        (icons::SYNC, t.loading_shell().into(), true)
                                    }
                                    CategoryTab::Secrets if !self.app.secrets_loaded => {
                                        (icons::SYNC, t.loading_secrets().into(), true)
                                    }
                                    CategoryTab::Snippets => (
                                        icons::SNIPPET,
                                        t.empty_snippets(&self.key_label(kopipe_core::UiKeyAction::NewItem)).into(),
                                        false,
                                    ),
                                    CategoryTab::Files => (icons::FOLDER, t.empty_files().into(), false),
                                    CategoryTab::Shell => (icons::TERMINAL, t.empty_shell().into(), false),
                                    CategoryTab::Secrets => {
                                        (icons::LOCK, t.empty_secrets().into(), false)
                                    }
                                    CategoryTab::Timeline if !self.app.history_loaded || !self.app.shell_loaded => {
                                        (icons::SYNC, t.loading_shell().into(), true)
                                    }
                                    CategoryTab::Timeline => {
                                        (icons::HISTORY, t.empty_timeline().into(), false)
                                    }
                                    CategoryTab::Trash if self.app.query.trim().is_empty() =>
                                        (icons::TRASH, t.bin_empty().into(), false),
                                    _ => (icons::SEARCH, t.empty_no_match().into(), false),
                                };
                                el.items_center().justify_center().child(
                                    render_empty_state(icon, msg, loading, &palette),
                                )
                            })
                            .map(|el| {
                                let room = simple.then(|| self.simple_preview(self.app.active_history_slice().get(history_idx?)?)).flatten();
                                el.child(self.selection_bar.paint(
                                    motion::ListKey { category: self.app.category, simple, len: visible_len, query: self.app.query.clone() },
                                    selected_idx,
                                    simple_view::selected_row_bg(self.selection_alpha(), &palette),
                                    rgb(palette.accent),
                                ))
                                .children(left_rows)
                                .children(room)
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

            let search_help_bar = self.render_search_help_bar(hover_btn_bg, cx);
            let folder_bar = self.folder_bar(cx);
            let shell_dir_bar = self.render_shell_dir_bar(hover_btn_bg, cx);
            let active_filter_bar = self.render_active_filter_bar(hover_btn_bg, cx);
            let prompt_role_bar = self.render_prompt_role_bar(hover_btn_bg, cx);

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
            .on_action(cx.listener(|this, _: &PrevFolder, w, cx| {
                if this.onboarding.is_some() {
                    this.onboarding_step_back(w, cx);
                } else {
                    this.step_folder(-1, w, cx);
                }
            }))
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
            .on_action(cx.listener(Self::save_form))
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
                } else if this.onboarding.is_some() {
                    this.onboarding_step_setup_option(-1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SettingsStepNext, window, cx| {
                if this.settings_open && this.settings_query.trim().is_empty() {
                    this.settings_step_focused_item(1, window, cx);
                } else if this.onboarding.is_some() {
                    this.onboarding_step_setup_option(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SettingsActivate, window, cx| {
                if this.settings_open && this.settings_query.trim().is_empty() {
                    this.settings_activate_focused_item(window, cx);
                } else if this.onboarding.is_some() {
                    this.onboarding_activate_setup_row(window, cx);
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
            .child(
                div()
                    .id("popup-body-surface")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap_2p5()
                    .when(compact_preview, |el| el.gap_1p5())
                    .opacity(if waiting_for_resize { 0.0 } else { view_opacity })
                    .children(body_sections),
            )
            .when_some(self.render_reader_overlay(window, cx), |el, overlay| {
                el.child(overlay)
            })
            // Floating toast notification (positioned clear of bottom action bars)
            .when_some(self.toast.clone(), |el, msg| {
                let undo = self.undo.is_some();
                el.child(
                    div()
                        .absolute()
                        // The selection bar takes up to three lines in the simple window.
                        .bottom(if selecting { rems(6.75).into() } else { Length::from(px(56.)) })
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

