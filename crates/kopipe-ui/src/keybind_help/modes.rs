use super::*;

impl KopipeWindow {
    // Mirror the order of the rendered layers. Only the frontmost mode owns the guide.
    pub(crate) fn keyboard_help(&self, rows: &ListRows, window: &Window, cx: &App) -> Help {
        let t = self.l10n();
        if let Some(palette) = &self.command_palette {
            let mut keys = Vec::new();
            let count = self.filtered_palette_commands().len();
            if let Some(folder) = palette.folder_prompt() {
                if count > 1 {
                    keys.push((
                        "↑ ↓ / Ctrl+P / Ctrl+N",
                        t.pick("Select folder", "フォルダーを選ぶ", "选择文件夹", "폴더 선택"),
                    ));
                }
                if count > 0 {
                    keys.push(("Enter", folder.title(t)));
                }
                keys.push(("Esc", t.close()));
                return Help::new(icons::FOLDER, folder.title(t), keys)
                    .note(self.folder_prompt_hint(folder, &palette.query));
            }
            if count > 1 {
                keys.push((
                    "↑ ↓ / Ctrl+P / Ctrl+N",
                    t.pick("Select command", "コマンドを選ぶ", "选择命令", "명령 선택"),
                ));
            }
            if count > 8 {
                keys.push(("PageUp / PageDown", t.pick("Jump 8 commands", "8 件ずつ移動", "跳转 8 项", "8개씩 이동")));
            }
            if count > 0 {
                keys.push(("Enter", t.pick("Run command", "実行する", "执行命令", "명령 실행")));
            }
            keys.push(("Esc", if palette.query.is_empty() { t.close() } else { clear_search(t) }));
            let close_palette = format!("{} / Ctrl+Space", self.key_label(kopipe_core::UiKeyAction::OpenCommandPalette));
            let mut rows_cow: Vec<Row> = keys.into_iter().map(|(k, l)| (k.into(), l)).collect();
            rows_cow.push((close_palette.into(), t.close()));
            let note = if count == 0 {
                t.palette_no_match()
            } else {
                t.pick(
                    "Type to filter commands and tabs.",
                    "入力してコマンドやタブを絞り込めます。",
                    "输入关键词筛选命令和标签。",
                    "입력하여 명령과 탭을 검색하세요.",
                )
            };
            return Help::new(icons::COMMAND, t.palette_title(), rows_cow).note(note);
        }
        if self.image_lightbox.is_some() {
            return Help::new(
                icons::IMAGE,
                t.pick("Image preview", "画像プレビュー", "图片预览", "이미지 미리 보기"),
                vec![("Esc", t.close())],
            );
        }
        if let Some(reader) = &self.reader_view {
            return self.reader_help(reader, rows, window, cx);
        }
        if let Some(onboarding) = &self.onboarding {
            let select_key = self.key_label(kopipe_core::UiKeyAction::SelectRow);
            let detail_key = self.key_label(kopipe_core::UiKeyAction::ToggleDetail);
            let keys: Vec<Row> = match onboarding.step {
                kopipe_app::OnboardingStep::Setup => vec![
                    ("Tab / ↑ ↓".into(), t.pick("Move between options", "項目を移動", "切换选项", "항목 이동")),
                    ("← →".into(), t.pick("Change language, theme, or Enter action", "言語・テーマ・Enter 動作を切替", "切换语言、主题或 Enter 行为", "언어·테마·Enter 동작 변경")),
                    ("Space".into(), t.pick("Record shortcut or resume recording", "キー録音・記録再開を実行", "录制快捷键或恢复记录", "단축키 녹음 / 기록 재개")),
                    ("Enter".into(), t.pick("Continue to Search", "検索体験へ進む", "继续体验搜索", "검색 체험으로 이동")),
                    ("Esc".into(), t.pick("Skip tutorial", "チュートリアルをスキップ", "跳过教程", "튜토리얼 건너뛰기")),
                ],
                kopipe_app::OnboardingStep::Search => vec![
                    ("Enter".into(), t.pick("Continue after matching", "絞り込み後に次へ進む", "匹配后继续", "검색 후 다음으로")),
                    ("Alt+←".into(), t.pick("Previous step", "前の手順へ戻る", "返回上一步", "이전 단계")),
                    ("Esc".into(), t.pick("Skip tutorial", "チュートリアルをスキップ", "跳过教程", "튜토리얼 건너뛰기")),
                ],
                kopipe_app::OnboardingStep::MultiPaste => vec![
                    ("↑ ↓ / Ctrl+P / Ctrl+N".into(), t.pick("Move cursor", "行を移動", "移动光标", "커서 이동")),
                    (select_key.into(), t.cmd_select_row()),
                    ("Shift+↑ ↓".into(), t.pick("Extend selection", "範囲選択", "扩展选区", "선택 확장")),
                    ("Enter".into(), t.pick("Paste into practice draft", "練習欄へ順番に貼る", "粘贴到模拟草稿", "연습란에 붙여넣기")),
                    ("Alt+←".into(), t.pick("Previous step", "前の手順へ戻る", "返回上一步", "이전 단계")),
                    ("Esc".into(), t.pick("Skip tutorial", "チュートリアルをスキップ", "跳过教程", "튜토리얼 건너뛰기")),
                ],
                kopipe_app::OnboardingStep::Explore => vec![
                    (detail_key.into(), t.pick("Toggle preview layout", "プレビュー表示を切替", "切换预览布局", "미리보기 전환")),
                    ("Alt+←".into(), t.pick("Previous step", "前の手順へ戻る", "返回上一步", "이전 단계")),
                    ("Enter".into(), t.pick("Finish tutorial", "チュートリアルを完了", "完成教程", "튜토리얼 완료")),
                    ("Esc".into(), t.pick("Skip tutorial", "チュートリアルをスキップ", "跳过教程", "튜토리얼 건너뛰기")),
                ],
            };
            return Help::new(icons::SPARKLE, t.onboarding_title(), keys)
                .note(t.onboarding_step_label(onboarding.step));
        }
        if self.settings_open {
            if !self.settings_query.trim().is_empty() {
                return Help::new(
                    icons::SEARCH,
                    t.pick("Search settings", "設定を検索", "搜索设置", "설정 검색"),
                    vec![
                        ("↑ ↓ / Ctrl+P / Ctrl+N", t.pick("Select match", "候補を選ぶ", "选择匹配项", "항목 선택")),
                        ("Enter", t.pick("Jump to setting", "設定項目へ移動", "跳转到设置项", "설정 항목으로 이동")),
                        ("Esc", clear_search(t)),
                        ("Ctrl+S", t.save_and_apply()),
                    ],
                );
            }
            let close_settings = format!("Esc / {}", self.key_label(kopipe_core::UiKeyAction::OpenSettings));
            let rows: Vec<Row> = vec![
                (
                    "Tab / Shift+Tab".into(),
                    t.pick("Next / previous section", "次／前のカテゴリへ", "下一栏 / 上一栏", "다음 / 이전 섹션"),
                ),
                ("Ctrl+1–8".into(), t.pick("Jump to section", "カテゴリを指定", "跳到指定分区", "섹션으로 이동")),
                ("↑ ↓ / Ctrl+P / Ctrl+N".into(), t.pick("Select setting", "項目を選ぶ", "选择设置项", "설정 항목 선택")),
                ("← →".into(), t.pick("Step option / reorder tab", "選択肢を変更／タブ並べ替え", "切换选项 / 调整标签顺序", "옵션 변경 / 탭 순서 이동")),
                ("Enter".into(), t.pick("Toggle or change setting", "設定を切替／変更", "切换或更改设置", "설정 전환 또는 변경")),
                ("/ / Ctrl+F".into(), t.pick("Search all settings", "すべての設定を検索", "搜索所有设置", "모든 설정 검색")),
                ("Ctrl+S".into(), t.save_and_apply()),
                (
                    close_settings.into(),
                    t.pick("Close without saving", "保存せずに閉じる", "不保存并关闭", "저장하지 않고 닫기"),
                ),
            ];
            return Help::new(icons::SETTINGS, t.settings_title(), rows)
            .note(t.settings_section_label(self.settings_section as usize));
        }
        if matches!(self.right_mode, RightPaneMode::Preview) {
            self.tab_help(rows)
        } else {
            self.form_help(window, cx)
        }
    }

    pub(crate) fn discard_help(&self) -> Help {
        let t = self.l10n();
        Help::new(
            icons::PENCIL,
            t.unsaved_changes(),
            vec![
                ("Esc", t.keep_editing()),
                if self.pastes_once() {
                    ("Ctrl+Enter", self.paste_once_label())
                } else {
                    ("Ctrl+Shift+D", t.discard_changes())
                },
            ],
        )
    }

    pub(crate) fn purge_help(&self, prompt: &trash::PurgePrompt) -> Help {
        let t = self.l10n();
        Help::new(
            icons::DELETE_FOREVER,
            prompt.question(t),
            vec![("Esc", t.cancel_btn()), ("Ctrl+Shift+D", t.delete_forever_btn())],
        )
        .note(t.pick(
            "This cannot be undone.",
            "この操作は取り消せません。",
            "此操作无法撤销。",
            "이 작업은 취소할 수 없습니다.",
        ))
    }

    fn reader_help(&self, reader: &reader_view::ReaderState, rows: &ListRows, window: &Window, cx: &App) -> Help {
        let t = self.l10n();
        let find = t.pick("Find in text", "本文内を検索", "在文中查找", "본문 검색");
        let stop = t.pick("Close search", "検索を閉じる", "关闭搜索", "검색 닫기");
        if reader.search_open && reader.search_input.focus_handle(cx).is_focused(window) {
            return Help::new(
                icons::SEARCH,
                find,
                vec![
                    ("Enter", t.pick("Return to text", "本文に戻る", "返回正文", "본문으로 돌아가기")),
                    ("Esc", if reader.search_query.is_empty() { stop } else { clear_search(t) }),
                ],
            );
        }
        let mut keys = vec![
            ("j k / ↓ ↑", t.pick("Move one line", "1 行ずつ移動", "逐行移动", "한 줄씩 이동")),
            ("Space b / PgDn PgUp", t.pick("Page down / up", "次／前のページへ", "下翻 / 上翻", "다음 / 이전 페이지")),
            ("g G / Home End", t.pick("First / last line", "先頭／末尾へ", "首行 / 末行", "첫 줄 / 마지막 줄")),
            ("/", find),
        ];
        if !reader.match_lines.is_empty() {
            keys.push((
                "n / N",
                t.pick("Next / previous match", "次／前の一致箇所へ", "下一处 / 上一处", "다음 / 이전 검색 결과"),
            ));
        }
        keys.extend([
            ("w", t.pick("Toggle word wrap", "折り返しを切り替え", "切换自动换行", "줄 바꿈 전환")),
            ("l", t.pick("Toggle line numbers", "行番号を切り替え", "切换行号", "줄 번호 전환")),
            ("+ / −", t.font_size_title()),
            ("y / Shift+Enter", t.pick("Copy full text", "全文をコピー", "复制全文", "전체 복사")),
            (
                "Enter",
                if self.app.default_copies() {
                    t.copy_btn()
                } else {
                    t.pick("Paste full text", "全文を貼り付け", "粘贴全文", "전체 붙여넣기")
                },
            ),
        ]);
        let palette_key = self.key_label(kopipe_core::UiKeyAction::OpenCommandPalette);
        let mut keys: Vec<Row> = keys.into_iter().map(|(k, l)| (k.into(), l)).collect();
        if let reader_view::ReaderSource::Clip(id) = reader.source
            && let ListRows::History(indices) = rows
            && let Some(&index) = indices.get(self.app.selected_idx)
            && self.app.active_history_slice()[index].id == id
        {
            keys.push(("e".into(), t.cmd_edit_inline()));
        }
        keys.push((palette_key.into(), t.palette_title()));
        keys.push(("q / Esc".into(), if reader.search_open { stop } else { t.close() }));
        let help = Help::new(icons::TEXT_DOC, t.reader_badge(), keys);
        if reader.source == reader_view::ReaderSource::MaskedSecret {
            help.note(t.pick(
                "Only the masked preview is available here.",
                "ここでコピー・貼り付けできるのは伏せ字のプレビューだけです。",
                "此处只能复制和粘贴已遮盖的预览。",
                "여기서는 가려진 미리 보기만 복사하고 붙여넣을 수 있습니다.",
            ))
        } else {
            help
        }
    }

    fn form_help(&self, window: &Window, cx: &App) -> Help {
        let t = self.l10n();
        let next_field = (
            "Tab / Shift+Tab",
            t.pick("Next / previous field", "次／前の入力欄へ", "下一项 / 上一项", "다음 / 이전 입력란"),
        );
        let save = ("Ctrl+Enter / Ctrl+S", t.save_label());
        let newline = ("Enter", t.pick("Insert line break", "改行", "换行", "줄 바꿈"));
        let (icon, title, mut keys) = match &self.right_mode {
            RightPaneMode::Preview => unreachable!(),
            RightPaneMode::NewHistoryForm { .. } => (icons::CLIPBOARD, t.new_text_label(self.app.category),
                vec![save, newline, ("Ctrl+Shift+E", t.cmd_external_editor())]),
            RightPaneMode::NewSecretForm { .. } => (
                icons::LOCK,
                t.cmd_new_secret(),
                vec![
                    next_field,
                    (
                        save.0,
                        t.pick(
                            "Encrypt and save locally",
                            "この端末に暗号化して保存",
                            "在本机加密保存",
                            "이 기기에 암호화되어 저장",
                        ),
                    ),
                ],
            ),
            RightPaneMode::NewSnippetForm { body_input, .. } => {
                let mut keys = vec![next_field, save];
                if body_input.focus_handle(cx).is_focused(window) {
                    keys.push(newline);
                }
                let title = if self.app.editing_snippet_id().is_some() { t.edit_snippet() } else { t.cmd_new_snippet() };
                (icons::CODE_TAGS, title, keys)
            }
            RightPaneMode::SnippetVariableForm { fields, .. } => {
                let mut keys = Vec::new();
                if fields.len() > 1 {
                    keys.push(next_field);
                }
                if fields
                    .iter()
                    .any(|field| matches!(field, PlaceholderField::Choice { focus, .. } if focus.is_focused(window)))
                {
                    keys.push(("← → / ↑ ↓", t.pick("Select option", "候補を選ぶ", "选择选项", "옵션 선택")));
                }
                let copies = matches!(
                    &self.app.draft,
                    Some(Draft { kind: DraftKind::Fields { strategy, .. }, .. }) if self.app.copies(*strategy)
                );
                let submit = if copies {
                    t.pick("Copy filled snippet", "入力した内容でコピー", "复制填好的片段", "입력한 스니펫 복사")
                } else {
                    t.pick("Paste filled snippet", "入力した内容で貼り付け", "粘贴填好的片段", "입력한 스니펫 붙여넣기")
                };
                keys.push(("Enter", submit));
                keys.push(("Ctrl+Enter / Ctrl+S", submit));
                (
                    icons::CODE_TAGS,
                    t.pick("Fill in snippet", "スニペットの変数入力", "填写片段变量", "스니펫 변수 입력"),
                    keys,
                )
            }
            RightPaneMode::InlineTextEdit { .. } | RightPaneMode::InlineImageEdit(_) => {
                let mut keys = vec![
                    ("Ctrl+Enter", self.paste_once_label()),
                    ("Ctrl+S", self.save_edit_label()),
                    ("Ctrl+Shift+S", t.save_file()),
                ];
                if let RightPaneMode::InlineImageEdit(state) = &self.right_mode {
                    if state.text_input_focused(window, cx) {
                        keys.push((
                            "Enter",
                            t.pick(
                                "Ready to click and place text",
                                "入力を終えて画像をクリック配置",
                                "完成输入并点击图片放置",
                                "입력 완료 후 이미지 클릭 배치",
                            ),
                        ));
                    } else {
                        keys.extend([
                            ("1", t.pick("Crop", "切り抜き", "裁剪", "자르기")),
                            ("2", t.pick("Highlight", "ハイライト", "高亮", "강조")),
                            ("3", t.pick("Mosaic", "モザイク", "马赛克", "모자이크")),
                            ("4", t.pick("Arrow", "矢印", "箭头", "화살표")),
                            ("5", t.pick("Text", "テキスト", "文本", "텍스트")),
                        ]);
                        if !state.ops.is_empty() {
                            keys.push((
                                "Ctrl+Z",
                                t.pick("Undo image edit", "画像の編集を元に戻す", "撤销图片编辑", "이미지 편집 실행 취소"),
                            ));
                        }
                        if !state.redo_ops.is_empty() {
                            keys.push((
                                "Ctrl+Shift+Z",
                                t.pick("Redo image edit", "画像の編集をやり直す", "重做图片编辑", "이미지 편집 다시 실행"),
                            ));
                        }
                    }
                    (icons::IMAGE, edit_image(t), keys)
                } else {
                    keys.push(("Ctrl+Alt+S", t.save_only()));
                    keys.push(newline);
                    keys.push(("Ctrl+Shift+E", t.cmd_external_editor()));
                    (icons::PENCIL, t.inline_edit_title(), keys)
                }
            }
        };
        if let Some(editor) = self.right_mode.text_editor()
            && (editor.focus_handle(cx).is_focused(window)
                || matches!(self.right_mode, RightPaneMode::NewSnippetForm { .. }))
        {
            keys.push(("Ctrl+Shift+I", t.insert_history()));
        }
        keys.push((
            "Esc",
            if let RightPaneMode::InlineImageEdit(state) = &self.right_mode
                && state.text_input_focused(window, cx)
            {
                t.pick("Back to tools", "ツール選択に戻る", "返回工具栏", "도구로 돌아가기")
            } else if self.draft_changed(cx) {
                t.pick("Review unsaved changes", "変更を破棄するか確認", "确认是否放弃更改", "변경 사항 버리기 확인")
            } else {
                t.cancel_btn()
            },
        ));
        let help = Help::new(icon, title, keys);
        match self.right_mode {
            RightPaneMode::NewSnippetForm { .. } => help.section(
                icons::CODE_TAGS,
                t.pick("Template examples", "変数の書き方", "模板变量示例", "변수 예시"),
                vec![
                    (
                        "{{name:default}}",
                        t.pick(
                            "Text with a default value",
                            "初期値付きの入力欄",
                            "带默认值的输入框",
                            "기본값이 있는 입력란",
                        ),
                    ),
                    ("{{uuid}}", t.pick("New UUID", "新しい UUID", "新 UUID", "새 UUID")),
                    ("{{date:+1d:%Y-%m-%d (%a)}}", t.pick("Tomorrow with weekday", "明日の日付と曜日", "明天的日期和星期", "내일 날짜와 요일")),
                    ("{{env|dev|prod}}", t.pick("Choice of values", "選択肢付きの入力欄", "可选值列表", "선택 목록")),
                ],
            ),
            RightPaneMode::InlineImageEdit(_) => help.note(t.pick(
                "Drag for Crop, Highlight, Mosaic, or Arrow. With Text, type a label and click the image.",
                "切り抜き・ハイライト・モザイク・矢印はドラッグ。テキストは入力して画像をクリックします。",
                "裁剪、高亮、马赛克和箭头在图上拖动；文本工具输入后点击图片放置。",
                "자르기·강조·모자이크·화살표는 드래그하고, 텍스트는 입력 후 이미지를 클릭하세요.",
            )),
            _ => help,
        }
    }
}

pub(super) fn clear_search(t: i18n::L10n) -> &'static str {
    t.clear_search()
}

pub(super) fn edit_image(t: i18n::L10n) -> &'static str {
    t.pick("Edit image", "画像を編集", "编辑图片", "이미지 편집")
}
