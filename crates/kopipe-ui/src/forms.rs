use crate::{
    ConfirmEditPaste, KopipeWindow, PlaceholderField, PromotePrompt, RightPaneMode, backend,
    image_editor::ImageEditorState,
};
use gpui_kit::component::input::{InputEvent, InputState, RopeExt, TextareaState};
use gpui_kit::component::Rope;
use gpui_kit::*;
use kopipe_app::{
    CategoryTab, Destination, Draft, DraftKind, Missing, Picked, SavedRow,
};
use kopipe_core::{
    ContentKind, PasteStrategy, PlaceholderKind, Snippet, extract_custom_placeholders,
};
use std::collections::BTreeMap;

impl KopipeWindow {
    pub(crate) fn ask_snippet_fields(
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

    pub(crate) fn step_snippet_choice(&mut self, idx: usize, delta: isize, cx: &mut Context<Self>) {
        if let RightPaneMode::SnippetVariableForm { fields, .. } = &mut self.right_mode
            && let Some(PlaceholderField::Choice { options, selected, .. }) = fields.get_mut(idx)
        {
            *selected = (*selected as isize + delta).rem_euclid(options.len() as isize) as usize;
            cx.notify();
        }
    }

    pub(crate) fn collect_snippet_form_values(&self, cx: &App) -> BTreeMap<String, String> {
        let Some(Draft { kind: DraftKind::Fields { placeholders, .. }, .. }) = &self.app.draft else {
            return BTreeMap::new();
        };
        let texts = self.right_mode.texts(cx);
        placeholders.iter().map(|field| field.name.clone()).zip(texts.iter().map(Rope::to_string)).collect()
    }

    pub(crate) fn submit_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Draft { kind: DraftKind::Fields { snippet, strategy, .. }, .. }) = &self.app.draft {
            let write = self.app.paste_snippet(snippet, &self.collect_snippet_form_values(cx), *strategy);
            self.finish_paste(write, window, cx);
        }
    }

    pub(crate) fn open_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app.category == CategoryTab::Snippets {
            if let Some(&snippet) = self.app.visible_snippets().get(self.app.selected_idx) {
                let snippet = snippet.clone();
                let folder = self.app.folder_of(&snippet).map(|f| f.name.clone()).unwrap_or_default();
                self.open_snippet_form(
                    self.app.category, (&folder, &snippet.title, &snippet.body),
                    snippet.image_blob_hash.clone(), Some(&snippet), window, cx,
                );
            }
            return;
        }
        if self.app.category == CategoryTab::Shell {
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

    pub(crate) fn open_form(&mut self, tab: CategoryTab, kind: DraftKind, form: RightPaneMode, cx: &mut Context<Self>) {
        let initial = form.texts(cx).iter().map(Rope::to_string).collect();
        self.app.open_draft(tab, Draft::new(kind, initial));
        self.right_mode = form;
        self.settle(cx);
    }

    pub(crate) fn open_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_discard(Destination::Snippet, window, cx) {
            return;
        }
        let folder = self.app.open_folder_name();
        self.open_new_snippet_prefilled(CategoryTab::Snippets, &folder, "", "", window, cx);
    }

    pub(crate) fn open_new_snippet_prefilled(
        &mut self,
        source_tab: CategoryTab,
        folder: &str,
        title: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_snippet_form(source_tab, (folder, title, body), None, None, window, cx);
    }

    pub(crate) fn open_snippet_form(
        &mut self,
        source_tab: CategoryTab,
        (folder, title, body): (&str, &str, &str),
        image_blob_hash: Option<String>,
        editing: Option<&Snippet>,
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
        let keyword = editing.and_then(|s| s.shortcut_keyword.as_deref()).unwrap_or_default();
        let keyword_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t.pick("Optional, e.g. ;sig", "任意・例 ;sig", "可选，例如 ;sig", "선택 사항, 예: ;sig"))
                .default_value(keyword.to_owned())
        });
        window.focus(&title_input.focus_handle(cx), cx);
        self.compact_mode = false;
        let form = RightPaneMode::NewSnippetForm {
            folder_input,
            title_input,
            body_input,
            keyword_input,
            image_blob_hash,
        };
        self.open_form(source_tab, DraftKind::Snippet { id: editing.map(|s| s.id) }, form, cx);
    }

    pub(crate) fn save_new_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RightPaneMode::NewSnippetForm {
            folder_input,
            title_input,
            body_input,
            keyword_input,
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
        let keyword = Some(value(keyword_input).to_string());
        match self.app.save_snippet_with_image(&folder, &title, &body, keyword, image_blob_hash) {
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

    pub(crate) fn ask_missing(&mut self, missing: Missing, input: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(crate) fn close_saved(&mut self, saved: Option<SavedRow>, window: &mut Window, cx: &mut Context<Self>) {
        match saved {
            None => return,
            Some(None) => self.set_search_query_text(String::new(), window, cx),
            Some(Some(_)) => self.run_work(cx),
        }
        self.exit_right_mode(window, cx);
    }

    pub(crate) fn open_new_history_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_history_draft(self.app.query.trim().to_string(), window, cx);
    }

    pub(crate) fn open_history_draft(&mut self, initial: String, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn save_new_history_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn save_inline_text_edit(&mut self, paste: bool, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn history_save_failed(&mut self, err: backend::HistorySaveError, cx: &mut Context<Self>) {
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

    pub(crate) fn open_new_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn save_new_secret_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn exit_right_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_picker = None;
        self.app.close_draft();
        self.right_mode = RightPaneMode::Preview;
        window.focus(&self.search_input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn promote_prompt_action(
        &mut self,
        _: &PromotePrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.promote_to_snippet(&self.targets(), window, cx);
    }

    pub(crate) fn promote_to_snippet(&mut self, rows: &[Picked], window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn save_edit_label(&self) -> &'static str {
        let t = self.l10n();
        if self.app.default_copies() {
            t.pick("Save and copy", "保存してコピー", "保存并复制", "저장하고 복사")
        } else {
            t.save_and_paste_btn()
        }
    }

    pub(crate) fn paste_once_label(&self) -> &'static str {
        if self.app.default_copies() {
            self.l10n().pick("Copy once", "今回だけコピー", "仅复制一次", "한 번만 복사")
        } else {
            self.l10n().paste_edited_btn()
        }
    }

    pub(crate) fn paste_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn confirm_edit_paste(
        &mut self,
        _: &ConfirmEditPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.onboarding.is_some() {
            return;
        }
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
}
