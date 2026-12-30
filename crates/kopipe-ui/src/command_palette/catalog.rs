use super::{PaletteCommand, PaletteCommandId};
use crate::{CategoryTab, KopipeWindow, i18n::L10n};
use crate::backend::DaemonStatus;
use kopipe_core::KopipeMatcher;

/// Other words that people type for a command in a Chinese or Korean interface, in simplified
/// characters. In `keywords`, they would add commands to Japanese searches.
fn local_words(id: &PaletteCommandId, t: L10n) -> &'static str {
    use PaletteCommandId::*;
    let (zh, ko) = match id {
        OpenReaderView => ("查看 检视", "보기 긴글 리더"),
        PasteSelected => ("贴上", "붙이기"),
        PasteRichHtml => ("带格式", "서식"),
        PasteAsMarkdown => ("标记语言", "마크다운"),
        CopyOnlySelected => ("拷贝", "카피"),
        TransformSelected(_) => ("转换 粘贴", "변환 붙여넣기"),
        EditSelected => ("修改", "수정"),
        OpenExternalEditor => ("外部编辑器", "에디터"),
        SaveToFile => ("储存 档案 导出 汇出", "내보내기"),
        TogglePin => ("固定 收藏 钉选", "즐겨찾기 핀"),
        DeleteSelected => ("删除 移除 垃圾桶", "삭제 지우기 제거"),
        OpenSelectedUrl => ("网页 网址 连结", "링크 주소 웹페이지"),
        PreviewLink => ("链接 连结 网址 标题", "링크 주소 웹페이지 제목"),
        NewHistoryRecord => ("新增 添加 历史", "추가 기록"),
        NewSnippet => ("新增 添加 代码片段 常用语 范本", "만들기 상용구"),
        NewSecret => ("新增 密码 机密 保管库", "비밀번호 암호 비밀 보관함"),
        CreateAgentBundle => ("新建 共享", "공유"),
        OpenBundles => ("继续 工作 储存", "작업 재개 계속"),
        PromotePrompt => ("范本", "변환"),
        GrabScreenText => ("截图 截屏 撷取 萤幕 提取 图片", "캡처 스크린샷 이미지 글자 인식"),
        PickColor => ("颜色 色彩 滴管 萤幕", "컬러 색깔 스포이트"),
        ToggleDetail => ("简单 详细 详情 切换", "간단 자세히 상세 전환"),
        ToggleCompactMode => ("精简 列表", "간결 목록"),
        ToggleExpandPreview => ("放大 全萤幕", "크게 전체화면"),
        CycleScope => ("搜寻 筛选", "필터"),
        ToggleIncognito => ("暂停 恢复 继续 隐私 无痕", "일시정지 재개 멈춤 개인정보"),
        SyncNow => ("同步 立即 远端 机器", "동기화 지금 원격 머신"),
        OpenSettings => ("偏好 选项 配置 主题", "환경설정 옵션 테마"),
        OpenKeybindings => ("快捷键 键位 按键 绑定", "단축키 키바인딩 키 설정"),
        OpenOnboarding => ("教程 新手 引导 欢迎 向导", "튜토리얼 안내 시작 가이드"),
        OpenKeyboardGuide => ("帮助 说明 快速键 键盘", "도움말 키보드"),
        AdjustFontSize(1..) => ("字号 字型 放大", "글자 폰트 확대"),
        AdjustFontSize(_) => ("字号 字型 缩小", "글자 폰트 축소"),
        ResetFontSize => ("字号 字型 默认 预设 重置", "글자 폰트 초기화"),
        SetWindowSize(..) => ("视窗 界面", "윈도우 화면"),
        SwitchTab(_) => ("标签页 分页", ""),
        SetLanguage("en") => ("语言 英语 英文", "언어 영어"),
        SetLanguage("ja") => ("语言 日语 日文", "언어 일본어"),
        SetLanguage("zh") => ("语言 汉语 国语", "언어 중국어"),
        SetLanguage("ko") => ("语言 韩语 韩文", "언어"),
        SetLanguage(_) => ("自动 系统", "자동 시스템"),
        SelectRow => ("多选 选取 批量", "다중 여러개 일괄"),
        Folder(_) => ("资料夹 移动 重命名 删除 新增", "이동 이름 삭제 만들기"),
    };
    t.pick("", "", zh, ko)
}

impl KopipeWindow {
    pub(super) fn palette_command_active(&self, id: PaletteCommandId) -> bool {
        match id {
            PaletteCommandId::SwitchTab(tab) => self.app.category == tab,
            PaletteCommandId::ToggleCompactMode => self.compact_mode,
            PaletteCommandId::ToggleExpandPreview => self.expanded_preview,
            PaletteCommandId::SetLanguage(code) => self.app.config.ui.language.eq_ignore_ascii_case(code),
            PaletteCommandId::SetWindowSize(w, h) => {
                (self.app.config.ui.width - w as f32).abs() < 1.0
                    && (self.app.config.ui.height - h as f32).abs() < 1.0
            }
            _ => false,
        }
    }

    pub(crate) fn build_palette_commands(&self) -> Vec<PaletteCommand> {
        let t = self.l10n();
        let view = t.pick("View", "表示", "视图", "보기");
        let action = t.pick("Action", "操作", "操作", "동작");
        let edit = t.edit_label();
        let create = t.pick("Create", "作成", "新建", "만들기");
        let agent = t.pick("Agent", "AI 連携", "AI 助手", "AI 연동");
        let tool = t.pick("Tool", "ツール", "工具", "도구");
        let app = t.pick("App", "アプリ", "应用", "앱");
        let lang_cat = t.pick("Language", "言語", "语言", "언어");
        let has_rows = self.app.visible_len() > 0;
        let browsing = matches!(self.right_mode, crate::RightPaneMode::Preview)
            && !self.settings_open
            && self.reader_view.is_none();
        let no_approval = self.pending_approval.is_none();
        let can_edit_item = browsing
            && has_rows
            && (self.app.category.is_active_history()
                || self.app.category == CategoryTab::Snippets
                || (self.app.category == CategoryTab::Files
                    && self
                        .app
                        .visible_recent_files()
                        .get(self.app.selected_idx.min(self.app.visible_len().saturating_sub(1)))
                        .is_some_and(|f| f.is_image)));
        let can_delete_item = browsing
            && has_rows
            && no_approval
            && !matches!(self.app.category, CategoryTab::Files | CategoryTab::Shell | CategoryTab::Timeline);
        let is_prompt_selected = browsing
            && has_rows
            && self.app.category.is_active_history()
            && self
                .app
                .visible_history()
                .get(self.app.selected_idx.min(self.app.visible_len().saturating_sub(1)))
                .is_some_and(|item| kopipe_core::is_agent_prompt_or_response(item.source_app.as_deref()));

        let mut cmds = Vec::new();
        let k = |action| std::borrow::Cow::Owned(self.key_label(action));
        if browsing && has_rows {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PasteSelected,
                category: action,
                title: t.cmd_paste_selected().to_string(),
                keywords: "paste insert 貼付 ペースト",
                shortcut: "Enter".into(),
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::CopyOnlySelected,
                category: action,
                title: t.cmd_copy_only().to_string(),
                keywords: "copy clipboard コピー",
                shortcut: "Shift+Enter".into(),
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::OpenReaderView,
                category: view,
                title: t.cmd_reader_view().to_string(),
                keywords: "reader view read long text scroll vim 長文 閲覧 読む ビュー",
                shortcut: k(kopipe_core::UiKeyAction::OpenReader),
            });
        }
        if browsing && no_approval && self.selected_rich_text().is_some() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PasteRichHtml,
                category: action,
                title: t.paste_rich_btn().into(),
                keywords: "paste rich html formatting 書式 リッチテキスト",
                shortcut: "".into(),
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PasteAsMarkdown,
                category: action,
                title: t.paste_markdown_btn().into(),
                keywords: "paste markdown md マークダウン",
                shortcut: "".into(),
            });
        }
        if browsing && no_approval && let Some(text) = self.transform_source() {
            use kopipe_core::TextTransform::*;
            let category = t.pick("Transform", "変換", "转换", "변환");
            for (transform, keywords) in [
                (StripUrlTracking, "clean url strip tracking utm 追跡 削除"),
                (UrlEncode, "url encode percent escape パーセント エンコード"),
                (UrlDecode, "url decode percent unescape パーセント デコード"),
                (JsonPretty, "pretty json format indent 整形"),
                (JsonMinify, "minify json compact 圧縮"),
                (Base64Encode, "base64 encode エンコード"),
                (Base64Decode, "base64 decode デコード"),
                (SingleLine, "single line whitespace 改行 結合"),
                (TrimDedent, "trim dedent indent whitespace 空白 インデント"),
                (QuoteLines, "quote lines markdown 引用"),
            ] {
                if transform.is_applicable(&text) {
                    cmds.push(PaletteCommand {
                        id: PaletteCommandId::TransformSelected(transform),
                        category,
                        title: t.transform_title(transform).into(),
                        keywords,
                        shortcut: "".into(),
                    });
                }
            }
        }
        if can_edit_item {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::EditSelected,
                category: edit,
                title: if self.app.category == CategoryTab::Snippets { t.edit_snippet() } else { t.cmd_edit_inline() }.into(),
                keywords: "edit inline modify 編集",
                shortcut: k(kopipe_core::UiKeyAction::EditSelected),
            });
        }
        if browsing && has_rows && self.app.category.is_active_history() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::OpenExternalEditor,
                category: edit,
                title: t.cmd_external_editor().to_string(),
                keywords: "editor vim nvim code external 外部エディタ",
                shortcut: "Ctrl+Shift+E".into(),
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::TogglePin,
                category: action,
                title: t.cmd_toggle_pin().to_string(),
                keywords: "pin star favorite ピン留め",
                shortcut: k(kopipe_core::UiKeyAction::TogglePin),
            });
        }
        if browsing && has_rows && self.app.category != CategoryTab::Files {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::SaveToFile,
                category: action,
                title: t.cmd_save_file().to_string(),
                keywords: "save export file ファイル保存",
                shortcut: "Ctrl+Shift+S".into(),
            });
        }
        if can_delete_item {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::DeleteSelected,
                category: action,
                title: match self.app.category {
                    CategoryTab::Secrets | CategoryTab::Snippets | CategoryTab::Trash => {
                        t.review_deletion()
                    }
                    _ => t.cmd_delete_item(),
                }
                .to_string(),
                keywords: "delete trash remove 削除 ゴミ箱",
                shortcut: k(kopipe_core::UiKeyAction::DeleteSelected),
            });
        }
        if browsing && self.selected_link().is_some() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::OpenSelectedUrl,
                category: action,
                title: t.cmd_open_url().to_string(),
                keywords: "url link browser open リンク ブラウザ",
                shortcut: "Ctrl+O".into(),
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PreviewLink,
                category: action,
                title: t.preview_link().to_string(),
                keywords: "url link page preview title リンク プレビュー ページ",
                shortcut: "Ctrl+I".into(),
            });
        }
        if browsing && self.app.category != CategoryTab::Secrets && has_rows && no_approval {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::SelectRow,
                category: action,
                title: t.cmd_select_row().to_owned(),
                keywords: "select multi batch pick across searches 選択 複数 追加 解除",
                shortcut: k(kopipe_core::UiKeyAction::SelectRow),
            });
        }
        cmds.extend(self.folder_commands());
        if browsing && matches!(self.right_mode, crate::RightPaneMode::Preview) && no_approval {
            let (shortcut, title) = self.view_key();
            cmds.push(PaletteCommand {
                id: PaletteCommandId::ToggleDetail,
                category: view,
                title: title.to_string(),
                keywords: "simple detail view toggle small window シンプル 詳細 切替",
                shortcut: shortcut.into(),
            });
        }
        if self.app.category != CategoryTab::Later {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::CycleScope,
                category: view,
                title: t.cmd_cycle_scope().to_string(),
                keywords: "scope global app filter スコープ 範囲",
                shortcut: k(kopipe_core::UiKeyAction::CycleScope),
            });
        }
        let new_key = k(kopipe_core::UiKeyAction::NewItem);
        cmds.extend([
            PaletteCommand {
                id: PaletteCommandId::NewHistoryRecord,
                category: create,
                title: t.new_text_label(self.app.category).to_string(),
                keywords: "add new history record multiline paste later 追加 履歴 後で貼る",
                shortcut: if matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Secrets) {
                    "".into()
                } else {
                    new_key.clone()
                },
            },
            PaletteCommand {
                id: PaletteCommandId::NewSnippet,
                category: create,
                title: t.cmd_new_snippet().to_string(),
                keywords: "add new snippet template スニペット テンプレート",
                shortcut: if self.app.category == CategoryTab::Snippets { new_key.clone() } else { "".into() },
            },
            PaletteCommand {
                id: PaletteCommandId::NewSecret,
                category: create,
                title: t.cmd_new_secret().to_string(),
                keywords: "add new secret vault token api key シークレット 機密",
                shortcut: if self.app.category == CategoryTab::Secrets { new_key } else { "".into() },
            },
        ]);
        if browsing && has_rows && self.app.category.can_bundle() && no_approval {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::CreateAgentBundle,
                category: agent,
                title: t.cmd_agent_bundle().to_string(),
                keywords: "agent mcp bundle context shared memory バンドル",
                shortcut: "Ctrl+B".into(),
            });
        }
        cmds.push(PaletteCommand {
            id: PaletteCommandId::OpenBundles,
            category: agent,
            title: t.saved_bundles().to_owned(),
            keywords: "saved resume bundle find work バンドル 作業 再開",
            shortcut: "Ctrl+Shift+B".into(),
        });
        if is_prompt_selected {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PromotePrompt,
                category: agent,
                title: t.cmd_promote_prompt().to_string(),
                keywords: "prompt template promote ai プロンプト テンプレ化",
                shortcut: "Ctrl+T".into(),
            });
        }
        for (tab, shortcut) in self.tabs_with_shortcuts() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::SwitchTab(tab),
                category: t.pick("Tab", "タブ", "标签页", "탭"),
                title: format!("{}: {}", t.cmd_tab_prefix(), t.tab_label(tab.as_str())),
                keywords: tab.as_str(),
                shortcut: shortcut.into(),
            });
        }
        let sz_prefix = t.cmd_window_size_prefix();
        let lang_prefix = t.language_title();
        cmds.extend([
            PaletteCommand {
                id: PaletteCommandId::GrabScreenText,
                category: tool,
                title: t.cmd_screen_ocr().to_string(),
                keywords: "ocr screen capture text grab 画像 テキスト抽出",
                shortcut: "Ctrl+Shift+O".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::PickColor,
                category: tool,
                title: t.cmd_pick_color().to_string(),
                keywords: "color picker eyedropper hex rgb カラー ピッカー",
                shortcut: "Ctrl+K".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::ToggleExpandPreview,
                category: view,
                title: t.cmd_expand_preview().to_string(),
                keywords: "expand fullscreen preview 拡大 プレビュー",
                shortcut: k(kopipe_core::UiKeyAction::ToggleExpandPreview),
            },
            PaletteCommand {
                id: PaletteCommandId::ToggleCompactMode,
                category: view,
                title: t.cmd_compact_mode().to_string(),
                keywords: "compact mode list layout コンパクト",
                shortcut: k(kopipe_core::UiKeyAction::ToggleCompact),
            },
            PaletteCommand {
                id: PaletteCommandId::ToggleIncognito,
                category: app,
                title: match self.daemon_status {
                    DaemonStatus::Offline | DaemonStatus::Failed(_) => t.refresh_recording(),
                    DaemonStatus::Paused => t.cmd_resume_recording(),
                    DaemonStatus::Live => t.cmd_pause_recording(),
                }
                .to_string(),
                keywords: "incognito pause resume privacy recording 一時停止 再開",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SyncNow,
                category: app,
                title: t.cmd_sync_now().to_string(),
                keywords: "sync now tailscale push pull remote hub 今すぐ同期 同期 今すぐ",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::OpenSettings,
                category: app,
                title: t.cmd_open_settings().to_string(),
                keywords: "settings preferences config theme 設定",
                shortcut: k(kopipe_core::UiKeyAction::OpenSettings),
            },
            PaletteCommand {
                id: PaletteCommandId::OpenKeybindings,
                category: app,
                title: t.configure_keybindings_label().to_string(),
                keywords: "keybindings shortcuts hotkey customize キーバインド ショートカット 設定",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::OpenOnboarding,
                category: app,
                title: t.start_tutorial_label().to_string(),
                keywords: "tutorial welcome onboarding walkthrough setup チュートリアル 初回 ガイド",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::OpenKeyboardGuide,
                category: app,
                title: t.cmd_keyboard_guide().to_string(),
                keywords: "help shortcuts keybindings guide ヘルプ ショートカット",
                shortcut: t.hold_ctrl().into(),
            },
            PaletteCommand {
                id: PaletteCommandId::AdjustFontSize(1),
                category: view,
                title: t.cmd_font_larger().to_string(),
                keywords: "font size larger bigger zoom text フォント 文字 大きく 拡大 字体 글꼴",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::AdjustFontSize(-1),
                category: view,
                title: t.cmd_font_smaller().to_string(),
                keywords: "font size smaller zoom text フォント 文字 小さく 縮小 字体 글꼴",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::ResetFontSize,
                category: view,
                title: t.cmd_font_reset().to_string(),
                keywords: "font size default reset フォント 文字 標準 リセット 字体 글꼴",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(820, 540),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (820×540)",
                    t.pick("Compact", "コンパクト", "紧凑", "작게")
                ),
                keywords: "window ui size compact small ウィンドウ 大きさ サイズ 小 窗口 창 크기",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(1060, 680),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (1060×680)",
                    t.pick("Standard", "標準", "标准", "표준")
                ),
                keywords: "window ui size standard default medium ウィンドウ 大きさ サイズ 標準 窗口 창 크기",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(1260, 780),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (1260×780)",
                    t.pick("Wide", "ワイド", "宽屏", "넓게")
                ),
                keywords: "window ui size wide large ウィンドウ 大きさ サイズ 広 窗口 창 크기",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(1440, 880),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (1440×880)",
                    t.pick("Large", "特大", "超大", "크게")
                ),
                keywords: "window ui size large big xl ウィンドウ 大きさ サイズ 大 窗口 창 크기",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("auto"),
                category: lang_cat,
                title: format!("{lang_prefix}: {}", t.pick("Auto (OS)", "自動 (OS)", "自动 (系统)", "자동 (OS)")),
                keywords: "language locale auto 言語 自動 语言 언어",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("en"),
                category: lang_cat,
                title: format!("{lang_prefix}: English"),
                keywords: "language english en 英語 言語",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("ja"),
                category: lang_cat,
                title: format!("{lang_prefix}: 日本語 (Japanese)"),
                keywords: "language japanese ja nihongo 日本語 言語",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("zh"),
                category: lang_cat,
                title: format!("{lang_prefix}: 中文 (Chinese)"),
                keywords: "language chinese zh zhongwen 中国語 中文 言語",
                shortcut: "".into(),
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("ko"),
                category: lang_cat,
                title: format!("{lang_prefix}: 한국어 (Korean)"),
                keywords: "language korean ko hanguk 韓国語 한국어 言語",
                shortcut: "".into(),
            },
        ]);

        cmds
    }

    pub(crate) fn filtered_palette_commands(&self) -> Vec<PaletteCommand> {
        if let Some((prompt, palette)) = self.command_palette.as_ref().and_then(|p| Some((p.folder?, p))) {
            return self.folder_choices(prompt, &palette.query);
        }
        let all = self.build_palette_commands();
        let query = self
            .command_palette
            .as_ref()
            .map(|p| p.query.trim())
            .unwrap_or("");
        let mru_bonus = |id: PaletteCommandId| -> i32 {
            self.recent_palette_commands
                .iter()
                .position(|r| *r == id)
                .map(|pos| (12 - pos as i32 * 2).max(2))
                .unwrap_or(0)
        };
        if query.is_empty() {
            if self.recent_palette_commands.is_empty() {
                return all;
            }
            let mut indexed: Vec<(usize, i32, PaletteCommand)> = all
                .into_iter()
                .enumerate()
                .map(|(i, cmd)| (i, mru_bonus(cmd.id), cmd))
                .collect();
            indexed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            return indexed.into_iter().map(|(_, _, cmd)| cmd).collect();
        }
        let q_lower = query.to_ascii_lowercase();
        let matcher = KopipeMatcher::with_romaji(query, self.app.config.features.romaji_search);
        let mut scored: Vec<(usize, i32, PaletteCommand)> = all
            .into_iter()
            .enumerate()
            .filter_map(|(idx, cmd)| {
                let english_tab = match cmd.id {
                    PaletteCommandId::SwitchTab(tab) => tab.english_label(),
                    _ => "",
                };
                let words = local_words(&cmd.id, self.l10n());
                let haystack = format!("{} {} {} {english_tab} {words}", cmd.category, cmd.title, cmd.keywords);
                if !matcher.matches_text(&haystack) {
                    return None;
                }
                let title_lower = cmd.title.to_ascii_lowercase();
                let mut score = if title_lower.starts_with(&q_lower) {
                    120
                } else if matcher.matches_text(&cmd.title) {
                    90
                } else if !english_tab.is_empty() && matcher.matches_text(english_tab) {
                    75
                } else if matcher.matches_text(cmd.keywords) || (!words.is_empty() && matcher.matches_text(words)) {
                    50
                } else {
                    25
                };
                score += mru_bonus(cmd.id);
                Some((idx, score, cmd))
            })
            .collect();
        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        scored.into_iter().map(|(_, _, cmd)| cmd).collect()
    }

}
