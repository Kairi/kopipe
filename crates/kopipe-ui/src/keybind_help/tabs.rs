use super::{
    modes::{clear_search, edit_image},
    *,
};
use crate::folders::FolderPrompt;

impl KopipeWindow {
    pub(super) fn tab_help(&self, rows: &ListRows) -> Help {
        let t = self.l10n();
        let len = rows.len();
        let mut keys = Vec::new();
        let mut note = None;
        let awaiting_approval = self.pending_approval.is_some();
        let selecting = !self.selection().is_empty();
        if selecting {
            keys.extend(self.selection_actions().into_iter().map(|action| (action.key, action.label)));
            note = self.app.selection_problem(self.app.default_copies()).map(|problem| problem.message(t));
        } else if len == 0 {
            note = Some(if self.app.query.trim().is_empty() {
                t.tab_description(self.app.category.as_str())
            } else {
                t.empty_no_match()
            });
        } else {
            self.item_keys(rows, &mut keys);
        }
        if !awaiting_approval && (len > 0 || self.app.query.trim().is_empty()) {
            let (k, l) = self.view_key();
            keys.push((k.into(), l));
        }
        if len > 0 && self.app.category != CategoryTab::Secrets && !awaiting_approval {
            keys.push((self.key_label(kopipe_core::UiKeyAction::SelectRow).into(), t.cmd_select_row()));
            if len > 1 {
                keys.push((
                    "Shift+↑ ↓".into(),
                    t.pick(
                        "Extend or shrink selection",
                        "選択範囲を広げる・狭める",
                        "扩大或缩小选区",
                        "선택 범위 늘리기 또는 줄이기",
                    ),
                ));
            }
        }
        if len > 0 && !selecting && self.app.category.can_bundle() && !awaiting_approval {
            keys.push(("Ctrl+B".into(), t.cmd_agent_bundle()));
        }
        if self.app.category == CategoryTab::Colors {
            keys.push(("Ctrl+K".into(), t.cmd_pick_color()));
        }
        if self.app.category == CategoryTab::Images {
            keys.push(("Ctrl+Shift+O".into(), t.cmd_screen_ocr()));
        }
        if awaiting_approval {
            note = Some(t.pick(
                "Use the approval buttons to allow or deny the request.",
                "シークレットの使用は承認・拒否ボタンで選んでください。",
                "请使用按钮批准或拒绝请求。",
                "버튼으로 시크릿 요청을 승인하거나 거부하세요.",
            ));
        }
        let new = match self.app.category {
            CategoryTab::Snippets => t.cmd_new_snippet(),
            CategoryTab::Secrets => t.cmd_new_secret(),
            _ => t.new_text_label(self.app.category),
        };
        let new_key = self.key_label(kopipe_core::UiKeyAction::NewItem);
        if self.app.query.is_empty() {
            keys.push((format!("Ctrl+A / {new_key}").into(), new));
        } else {
            keys.push((new_key.into(), new));
        }
        let mut help = Help::new(icons::category_icon(self.app.category), t.tab_label(self.app.category.as_str()), keys);
        if let Some(note) = note {
            help = help.note(note);
        }
        let tabs = self.tabs_with_shortcuts();
        if tabs.len() > 1 {
            help.tabs = tabs
                .map(|(tab, number)| TabKey { tab, number, initial: tab.mnemonic().1, label: t.tab_label(tab.as_str()) })
                .collect();
        }
        let navigation = self.navigation_keys(rows, !help.tabs.is_empty());
        help.section(
            icons::COMPASS,
            t.pick("Navigate & search", "移動と検索", "导航与搜索", "이동 및 검색"),
            navigation,
        )
        .section(
            icons::KEYBOARD,
            t.pick("Tools & display", "ツールと表示", "工具与显示", "도구 및 보기"),
            self.tool_keys(),
        )
    }

    fn activation_keys(&self, paste: &'static str, copy: &'static str) -> [Row; 2] {
        [
            ("Enter".into(), if self.app.default_copies() { copy } else { paste }),
            ("Shift+Enter".into(), copy),
        ]
    }

    fn item_keys(&self, rows: &ListRows, keys: &mut Vec<Row>) {
        let t = self.l10n();
        let idx = self.app.selected_idx.min(rows.len() - 1);
        match rows {
            ListRows::History(indices) => {
                let item = &self.app.active_history_slice()[indices[idx]];
                self.history_keys(item, keys);
            }
            ListRows::Snippets(indices) => {
                let snippet = &self.app.snippets.snippets[indices[idx]];
                let fields = !extract_custom_placeholders(&snippet.body).is_empty();
                keys.extend(self.activation_keys(
                    if fields {
                        t.pick(
                            "Fill in, then paste",
                            "変数を入力して貼り付け",
                            "填写变量后粘贴",
                            "변수 입력 후 붙여넣기",
                        )
                    } else {
                        t.pick("Paste expanded snippet", "展開して貼り付け", "粘贴展开的片段", "스니펫을 펼쳐 붙여넣기")
                    },
                    if fields {
                        t.pick("Fill in, then copy", "変数を入力してコピー", "填写变量后复制", "변수 입력 후 복사")
                    } else {
                        t.pick("Copy expanded snippet", "展開してコピー", "复制展开的片段", "스니펫을 펼쳐 복사")
                    },
                ));
                keys.extend([
                    (self.key_label(kopipe_core::UiKeyAction::EditSelected).into(), t.edit_snippet()),
                    (self.key_label(kopipe_core::UiKeyAction::OpenReader).into(), t.pick("Read template", "テンプレートを読む", "阅读模板", "템플릿 읽기")),
                    (
                        "Ctrl+Shift+S".into(),
                        t.pick(
                            "Save template to file",
                            "テンプレートをファイルに保存",
                            "将模板保存到文件",
                            "템플릿을 파일로 저장",
                        ),
                    ),
                    ("Ctrl+M".into(), FolderPrompt::Move.title(t)),
                ]);
                if self.pending_approval.is_none() {
                    keys.push((self.key_label(kopipe_core::UiKeyAction::DeleteSelected).into(), t.review_deletion()));
                }
            }
            ListRows::Files(indices) => {
                keys.extend([
                    (
                        "Enter".into(),
                        if self.app.default_copies() {
                            t.pick("Copy file URI", "ファイルの URI をコピー", "复制文件 URI", "파일 URI 복사")
                        } else {
                            t.pick("Paste file URI", "ファイルの URI を貼り付け", "粘贴文件 URI", "파일 URI 붙여넣기")
                        },
                    ),
                    (
                        "Shift+Enter".into(),
                        t.pick("Copy file path", "ファイルのパスをコピー", "复制文件路径", "파일 경로 복사"),
                    ),
                ]);
                let file = &self.app.recent_files[indices[idx]];
                keys.push((self.key_label(kopipe_core::UiKeyAction::OpenReader).into(), if file.is_image && file.path.is_file() {
                    t.pick("Enlarge image", "画像を拡大", "放大图片", "이미지 확대")
                } else {
                    t.pick("Read file path", "パスを閲覧モードで開く", "阅读文件路径", "파일 경로 읽기")
                }));
                if file.is_image && self.app.config.features.image_editor && file.path.is_file() {
                    keys.push((self.key_label(kopipe_core::UiKeyAction::EditSelected).into(), edit_image(t)));
                }
            }
            ListRows::Secrets(indices) => {
                keys.extend(self.activation_keys(
                    t.pick("Paste secret", "シークレットを貼り付け", "粘贴密钥", "시크릿 붙여넣기"),
                    t.pick("Copy secret", "シークレットをコピー", "复制密钥", "시크릿 복사"),
                ));
                keys.extend([
                    (
                        self.key_label(kopipe_core::UiKeyAction::OpenReader).into(),
                        t.pick(
                            "Read masked preview",
                            "伏せ字のプレビューを読む",
                            "阅读隐藏内容的预览",
                            "가려진 미리 보기 읽기",
                        ),
                    ),
                    (self.key_label(kopipe_core::UiKeyAction::TogglePin).into(), pin_label(t, self.app.secrets[indices[idx]].pinned)),
                ]);
                if self.pending_approval.is_none() {
                    keys.push((self.key_label(kopipe_core::UiKeyAction::DeleteSelected).into(), t.review_deletion()));
                }
            }
            ListRows::Shell(_) => keys.extend(self.command_keys(t)),
            ListRows::Timeline(entries) => match entries[idx].source {
                TimelineSource::Shell => keys.extend(self.command_keys(t)),
                TimelineSource::Clipboard => {
                    keys.extend(self.activation_keys(
                        t.pick(
                            "Paste clipboard item",
                            "履歴の項目を貼り付け",
                            "粘贴剪贴板项目",
                            "클립보드 항목 붙여넣기",
                        ),
                        t.pick("Copy clipboard item", "履歴の項目をコピー", "复制剪贴板项目", "클립보드 항목 복사"),
                    ));
                    let item = &self.app.items[entries[idx].index];
                    keys.push((
                        self.key_label(kopipe_core::UiKeyAction::OpenReader).into(),
                        t.pick("Read entry text", "履歴のテキストを読む", "阅读记录文本", "기록 텍스트 읽기"),
                    ));
                    if item.kind == ContentKind::Url {
                        keys.push(("Ctrl+O".into(), t.cmd_open_url()));
                    }
                    keys.push((self.key_label(kopipe_core::UiKeyAction::TogglePin).into(), pin_label(t, item.pinned)));
                    if self.pending_approval.is_none() {
                        keys.push((self.key_label(kopipe_core::UiKeyAction::DeleteSelected).into(), t.cmd_delete_item()));
                    }
                    keys.push(("Ctrl+Shift+S".into(), t.save_file()));
                }
            },
        }
    }

    fn history_keys(&self, item: &HistoryItem, keys: &mut Vec<Row>) {
        let t = self.l10n();
        let text = item.text_content.as_deref().unwrap_or("");
        let trash = self.app.category == CategoryTab::Trash;
        let (paste, copy) = if trash {
            (
                t.pick("Paste without restoring", "復元せずに貼り付け", "粘贴但不还原", "복원하지 않고 붙여넣기"),
                t.pick("Copy without restoring", "復元せずにコピー", "复制但不还原", "복원하지 않고 복사"),
            )
        } else if kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()) && item.text_content.is_some() {
            (
                t.pick("Paste cleaned text", "整形した本文を貼り付け", "粘贴整理后的正文", "정리된 본문 붙여넣기"),
                t.pick("Copy cleaned text", "整形した本文をコピー", "复制整理后的正文", "정리된 본문 복사"),
            )
        } else {
            (t.paste_label(), t.copy_btn())
        };
        keys.extend(self.activation_keys(paste, copy));
        if trash && self.pending_approval.is_none() {
            keys.push((
                "Ctrl+Enter".into(),
                t.pick("Restore from Bin", "ゴミ箱から復元", "从回收站还原", "휴지통에서 복원"),
            ));
            keys.push((self.key_label(kopipe_core::UiKeyAction::DeleteSelected).into(), t.review_deletion()));
        }
        if item.kind == ContentKind::Url && !text.is_empty() {
            keys.push(("Ctrl+I".into(), t.preview_link()));
            keys.push(("Ctrl+O".into(), t.cmd_open_url()));
        }
        if !trash && item.pinned {
            keys.push((self.key_label(kopipe_core::UiKeyAction::TogglePin).into(), pin_label(t, true)));
        }
        if !text.trim().is_empty() {
            keys.push((
                "Ctrl+T".into(),
                if self.app.category == CategoryTab::Prompts {
                    t.cmd_promote_prompt()
                } else {
                    t.pick(
                        "Turn text into a snippet",
                        "テキストをスニペット化",
                        "将文本转为片段",
                        "텍스트를 스니펫으로 변환",
                    )
                },
            ));
        }
        let image_available = self.image_preview_path(item).is_some();
        if image_available {
            keys.push((self.key_label(kopipe_core::UiKeyAction::OpenReader).into(), t.pick("Enlarge image", "画像を拡大", "放大图片", "이미지 확대")));
            if self.app.config.features.image_editor {
                keys.push((self.key_label(kopipe_core::UiKeyAction::EditSelected).into(), edit_image(t)));
            }
        } else if !text.is_empty() {
            keys.push((self.key_label(kopipe_core::UiKeyAction::OpenReader).into(), t.pick("Open in reader", "閲覧モードで開く", "打开阅读模式", "읽기 모드 열기")));
        }
        if item.kind != ContentKind::Image && item.text_content.is_some() {
            keys.push((self.key_label(kopipe_core::UiKeyAction::EditSelected).into(), t.inline_edit_title()));
            keys.push(("Ctrl+Shift+E".into(), t.cmd_external_editor()));
        }
        if !trash {
            if !item.pinned {
                keys.push((self.key_label(kopipe_core::UiKeyAction::TogglePin).into(), pin_label(t, false)));
            }
            if self.pending_approval.is_none() {
                keys.push((self.key_label(kopipe_core::UiKeyAction::DeleteSelected).into(), t.cmd_delete_item()));
            }
        }
        if image_available || (item.blob_hash.is_none() && item.text_content.is_some()) {
            keys.push(("Ctrl+Shift+S".into(), t.save_file()));
        }
    }

    fn command_keys(&self, t: i18n::L10n) -> [Row; 4] {
        let [enter, copy] = self.activation_keys(
            t.pick("Paste command", "コマンドを貼り付け", "粘贴命令", "명령어 붙여넣기"),
            t.pick("Copy command", "コマンドをコピー", "复制命令", "명령어 복사"),
        );
        [
            enter,
            copy,
            (self.key_label(kopipe_core::UiKeyAction::OpenReader).into(), t.pick("Read command", "コマンドを読む", "阅读命令", "명령어 읽기")),
            ("Ctrl+Shift+S".into(), t.save_file()),
        ]
    }

    fn navigation_keys(&self, rows: &ListRows, can_switch: bool) -> Vec<Row> {
        let t = self.l10n();
        let mut keys = Vec::new();
        if can_switch && !self.is_simple() {
            keys.push((
                "Tab / Shift+Tab".into(),
                t.pick("Next / previous tab", "次／前のタブへ", "下一标签 / 上一标签", "다음 / 이전 탭"),
            ));
        }
        if self.app.category == CategoryTab::Snippets && self.app.query.is_empty() && !self.app.snippets.folders.is_empty() {
            keys.push(("← →".into(), t.pick("Previous / next folder", "前／次のフォルダーへ", "上一个 / 下一个文件夹", "이전 / 다음 폴더")));
        }
        let len = rows.len();
        if len > 1 {
            keys.push(("↑ ↓ / Ctrl+P / Ctrl+N".into(), t.pick("Move selection", "選択を移動", "移动选择", "선택 이동")));
        }
        if len > 10 {
            keys.push(("PageUp / PageDown".into(), t.pick("Move 10 rows", "10 行ずつ移動", "移动 10 行", "10행씩 이동")));
        }
        if self.is_simple() && self.app.has_saved_above() {
            keys.push((
                "↑".into(),
                t.pick(
                    "From the newest, Later and Favorites",
                    "最新の行から「後で貼る」とお気に入りへ",
                    "从最新一条转到稍后粘贴和收藏",
                    "최신 항목에서 나중에·즐겨찾기로",
                ),
            ));
        }
        if len > 0 && !self.app.history_pending() && self.selection().is_empty() {
            let range =
                ["", "Alt+1", "Alt+1–2", "Alt+1–3", "Alt+1–4", "Alt+1–5", "Alt+1–6", "Alt+1–7", "Alt+1–8", "Alt+1–9"];
            let copy = self.app.default_copies();
            keys.push((
                range[len.min(9)].into(),
                if copy {
                    t.pick("Copy by item number", "番号で直接コピー", "按编号复制", "번호로 복사")
                } else {
                    t.pick("Paste by item number", "番号で直接貼り付け", "按编号粘贴", "번호로 붙여넣기")
                },
            ));
            keys.push((
                "Alt+V".into(),
                if copy {
                    t.pick(
                        "Cycle, release Alt to copy",
                        "順に選び、Alt を離してコピー",
                        "循环选择，松开 Alt 复制",
                        "항목을 고르고 Alt를 놓아 복사",
                    )
                } else {
                    t.pick(
                        "Cycle, release Alt to paste",
                        "順に選び、Alt を離して貼り付け",
                        "循环选择，松开 Alt 粘贴",
                        "항목을 고르고 Alt를 놓아 붙여넣기",
                    )
                },
            ));
        }
        if !self.app.query.is_empty() {
            keys.push(("Ctrl+A".into(), t.select_search_text()));
        }
        let scope_key = self.key_label(kopipe_core::UiKeyAction::CycleScope);
        if self.app.category != CategoryTab::Later && matches!(rows, ListRows::History(_))
            && self.app.target_window.as_ref().is_some_and(|w| !w.app_class.is_empty())
        {
            keys.push((scope_key.into(), t.cmd_cycle_scope()));
        } else if self.app.category == CategoryTab::Shell && self.app.active_shell_cwd.is_some() {
            keys.push((
                scope_key.into(),
                t.pick(
                    "Toggle current folder filter",
                    "現在のフォルダーで絞り込み・解除",
                    "切换当前目录筛选",
                    "현재 폴더 필터 전환",
                ),
            ));
        }
        let esc = if !self.app.query.is_empty() {
            clear_search(t)
        } else if self.search_help_open {
            t.pick("Hide search filters", "検索フィルターを閉じる", "隐藏搜索筛选", "검색 필터 숨기기")
        } else if self.expanded_preview {
            t.pick("Collapse preview", "拡大表示を終了", "收起预览", "미리 보기 축소")
        } else if !self.selection().is_empty() {
            t.pick("Clear selection", "複数選択を解除", "清除多选", "다중 선택 해제")
        } else {
            t.close()
        };
        keys.push(("Esc".into(), esc));
        keys.push((
            t.pick("Search", "検索", "搜索", "검색").into(),
            match self.app.category {
                CategoryTab::Secrets => t.pick(
                    "Label, detector or source app",
                    "名前・検出元・アプリ名",
                    "名称、检测器或来源应用",
                    "이름, 감지기 또는 출처 앱",
                ),
                CategoryTab::Snippets => t.pick(
                    "Title, body, folder or shortcut",
                    "タイトル・本文・フォルダー・短縮語",
                    "标题、正文、文件夹或缩写",
                    "제목, 본문, 폴더 또는 단축어",
                ),
                CategoryTab::Files => {
                    t.pick("File or folder name", "ファイル名・フォルダー名", "文件名或文件夹名", "파일 또는 폴더 이름")
                }
                CategoryTab::Shell => "dir:src  ·  app:zsh  ·  len:>20",
                CategoryTab::Timeline => "after:24h  ·  before:7d  ·  dir:src",
                CategoryTab::Text => "len:>100  ·  app:zed  ·  after:today",
                CategoryTab::Links => "app:firefox  ·  after:7d  ·  uses:>2",
                CategoryTab::Images | CategoryTab::Colors => "after:today  ·  app:firefox",
                CategoryTab::Prompts => "app:claude  ·  len:>100  ·  after:24h",
                CategoryTab::All | CategoryTab::Later | CategoryTab::Trash | CategoryTab::Pinned => "kind:url  ·  host:omarchy  ·  after:24h  ·  uses:>2",
            },
        ));
        keys
    }

    fn tool_keys(&self) -> Vec<Row> {
        let t = self.l10n();
        let mut keys = Vec::new();
        if self.undo.is_some() {
            keys.push(("Ctrl+Z".into(), t.pick("Undo the deletion", "直前の削除を取り消す", "撤销刚才的删除", "방금 삭제 취소")));
        }
        if self.pending_approval.is_none() {
            keys.push(("Ctrl+Shift+B".into(), t.saved_bundles()));
        }
        let palette_key = format!("{} / Ctrl+Space", self.key_label(kopipe_core::UiKeyAction::OpenCommandPalette));
        keys.push((palette_key.into(), t.palette_title()));
        if self.app.category != CategoryTab::Colors {
            keys.push(("Ctrl+K".into(), t.cmd_pick_color()));
        }
        if self.app.category != CategoryTab::Images {
            keys.push(("Ctrl+Shift+O".into(), t.cmd_screen_ocr()));
        }
        keys.extend([
            (self.key_label(kopipe_core::UiKeyAction::ToggleExpandPreview).into(), t.cmd_expand_preview()),
            (self.key_label(kopipe_core::UiKeyAction::ToggleCompact).into(), t.cmd_compact_mode()),
            (self.key_label(kopipe_core::UiKeyAction::OpenSettings).into(), t.settings_title()),
        ]);
        keys
    }
}

pub(crate) fn pin_label(t: i18n::L10n, pinned: bool) -> &'static str {
    if pinned {
        t.pick("Unpin", "ピン留めを外す", "取消置顶", "고정 해제")
    } else {
        t.pick("Pin", "ピン留めする", "置顶", "고정")
    }
}
