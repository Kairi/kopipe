use crate::backend::{self, DaemonStatus};
use crate::folders::{FolderPrompt, FolderStep};
use crate::{CategoryTab, KopipeWindow, follow_composing, highlight, i18n::L10n, icons, search_text};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{KopipeConfig, KopipeMatcher, PasteStrategy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaletteCommandId {
    OpenReaderView,
    PasteSelected,
    CopyOnlySelected,
    SelectRow,
    EditSelected,
    OpenExternalEditor,
    SaveToFile,
    TogglePin,
    DeleteSelected,
    OpenSelectedUrl,
    PreviewLink,
    NewHistoryRecord,
    NewSnippet,
    NewSecret,
    CreateAgentBundle,
    OpenBundles,
    PromotePrompt,
    GrabScreenText,
    PickColor,
    ToggleDetail,
    ToggleCompactMode,
    ToggleExpandPreview,
    CycleScope,
    ToggleIncognito,
    SyncNow,
    OpenSettings,
    OpenKeyboardGuide,
    AdjustFontSize(i8),
    ResetFontSize,
    SetWindowSize(u16, u16),
    SwitchTab(CategoryTab),
    SetLanguage(&'static str),
    Folder(FolderStep),
}

#[derive(Debug, Clone)]
pub(crate) struct PaletteCommand {
    pub(crate) id: PaletteCommandId,
    pub(crate) category: &'static str,
    pub(crate) title: String,
    pub(crate) keywords: &'static str,
    pub(crate) shortcut: &'static str,
}

pub(crate) struct CommandPaletteState {
    restore: FocusHandle,
    /// Asks for a folder instead of a command.
    folder: Option<FolderPrompt>,
    pub(crate) input: Entity<InputState>,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) scroll: ScrollHandle,
    pub(crate) _sub: Subscription,
}

impl CommandPaletteState {
    pub(crate) fn folder_prompt(&self) -> Option<FolderPrompt> {
        self.folder
    }
}

/// Other words that people type for a command in a Chinese or Korean interface, in simplified
/// characters. In `keywords`, they would add commands to Japanese searches.
fn local_words(id: &PaletteCommandId, t: L10n) -> &'static str {
    use PaletteCommandId::*;
    let (zh, ko) = match id {
        OpenReaderView => ("查看 检视", "보기 긴글 리더"),
        PasteSelected => ("贴上", "붙이기"),
        CopyOnlySelected => ("拷贝", "카피"),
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
    fn palette_command_active(&self, id: PaletteCommandId) -> bool {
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
        let edit = t.pick("Edit", "編集", "编辑", "편집");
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
        if browsing && has_rows {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PasteSelected,
                category: action,
                title: t.cmd_paste_selected().to_string(),
                keywords: "paste insert 貼付 ペースト",
                shortcut: "Enter",
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::CopyOnlySelected,
                category: action,
                title: t.cmd_copy_only().to_string(),
                keywords: "copy clipboard コピー",
                shortcut: "Shift+Enter",
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::OpenReaderView,
                category: view,
                title: t.cmd_reader_view().to_string(),
                keywords: "reader view read long text scroll vim 長文 閲覧 読む ビュー",
                shortcut: "Ctrl+R",
            });
        }
        if can_edit_item {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::EditSelected,
                category: edit,
                title: t.cmd_edit_inline().to_string(),
                keywords: "edit inline modify 編集",
                shortcut: "Ctrl+E",
            });
        }
        if browsing && has_rows && self.app.category.is_active_history() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::OpenExternalEditor,
                category: edit,
                title: t.cmd_external_editor().to_string(),
                keywords: "editor vim nvim code external 外部エディタ",
                shortcut: "Ctrl+Shift+E",
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::TogglePin,
                category: action,
                title: t.cmd_toggle_pin().to_string(),
                keywords: "pin star favorite ピン留め",
                shortcut: "Ctrl+S",
            });
        }
        if browsing && has_rows && self.app.category != CategoryTab::Files {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::SaveToFile,
                category: action,
                title: t.cmd_save_file().to_string(),
                keywords: "save export file ファイル保存",
                shortcut: "Ctrl+Shift+S",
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
                shortcut: "Ctrl+D",
            });
        }
        if browsing && self.selected_link().is_some() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::OpenSelectedUrl,
                category: action,
                title: t.cmd_open_url().to_string(),
                keywords: "url link browser open リンク ブラウザ",
                shortcut: "Ctrl+O",
            });
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PreviewLink,
                category: action,
                title: t.preview_link().to_string(),
                keywords: "url link page preview title リンク プレビュー ページ",
                shortcut: "Ctrl+I",
            });
        }
        if browsing && self.app.category != CategoryTab::Secrets && has_rows && no_approval {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::SelectRow,
                category: action,
                title: t.cmd_select_row().to_owned(),
                keywords: "select multi batch pick across searches 選択 複数 追加 解除",
                shortcut: "Ctrl+X",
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
                shortcut,
            });
        }
        if self.app.category != CategoryTab::Later {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::CycleScope,
                category: view,
                title: t.cmd_cycle_scope().to_string(),
                keywords: "scope global app filter スコープ 範囲",
                shortcut: "Ctrl+F",
            });
        }
        cmds.extend([
            PaletteCommand {
                id: PaletteCommandId::NewHistoryRecord,
                category: create,
                title: t.new_text_label(self.app.category).to_string(),
                keywords: "add new history record multiline paste later 追加 履歴 後で貼る",
                shortcut: if matches!(self.app.category, CategoryTab::Snippets | CategoryTab::Secrets) {
                    ""
                } else {
                    "Ctrl+Shift+A"
                },
            },
            PaletteCommand {
                id: PaletteCommandId::NewSnippet,
                category: create,
                title: t.cmd_new_snippet().to_string(),
                keywords: "add new snippet template スニペット テンプレート",
                shortcut: if self.app.category == CategoryTab::Snippets { "Ctrl+Shift+A" } else { "" },
            },
            PaletteCommand {
                id: PaletteCommandId::NewSecret,
                category: create,
                title: t.cmd_new_secret().to_string(),
                keywords: "add new secret vault token api key シークレット 機密",
                shortcut: if self.app.category == CategoryTab::Secrets { "Ctrl+Shift+A" } else { "" },
            },
        ]);
        if browsing && has_rows && self.app.category.can_bundle() && no_approval {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::CreateAgentBundle,
                category: agent,
                title: t.cmd_agent_bundle().to_string(),
                keywords: "agent mcp bundle context shared memory バンドル",
                shortcut: "Ctrl+B",
            });
        }
        cmds.push(PaletteCommand {
            id: PaletteCommandId::OpenBundles,
            category: agent,
            title: t.saved_bundles().to_owned(),
            keywords: "saved resume bundle find work バンドル 作業 再開",
            shortcut: "Ctrl+Shift+B",
        });
        if is_prompt_selected {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::PromotePrompt,
                category: agent,
                title: t.cmd_promote_prompt().to_string(),
                keywords: "prompt template promote ai プロンプト テンプレ化",
                shortcut: "Ctrl+T",
            });
        }
        for (tab, shortcut) in self.tabs_with_shortcuts() {
            cmds.push(PaletteCommand {
                id: PaletteCommandId::SwitchTab(tab),
                category: t.pick("Tab", "タブ", "标签页", "탭"),
                title: format!("{}: {}", t.cmd_tab_prefix(), t.tab_label(tab.as_str())),
                keywords: tab.as_str(),
                shortcut,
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
                shortcut: "Ctrl+Shift+O",
            },
            PaletteCommand {
                id: PaletteCommandId::PickColor,
                category: tool,
                title: t.cmd_pick_color().to_string(),
                keywords: "color picker eyedropper hex rgb カラー ピッカー",
                shortcut: "Ctrl+K",
            },
            PaletteCommand {
                id: PaletteCommandId::ToggleExpandPreview,
                category: view,
                title: t.cmd_expand_preview().to_string(),
                keywords: "expand fullscreen preview 拡大 プレビュー",
                shortcut: "Ctrl+L",
            },
            PaletteCommand {
                id: PaletteCommandId::ToggleCompactMode,
                category: view,
                title: t.cmd_compact_mode().to_string(),
                keywords: "compact mode list layout コンパクト",
                shortcut: "Ctrl+/",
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
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SyncNow,
                category: app,
                title: t.cmd_sync_now().to_string(),
                keywords: "sync now tailscale push pull remote hub 今すぐ同期 同期 今すぐ",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::OpenSettings,
                category: app,
                title: t.cmd_open_settings().to_string(),
                keywords: "settings preferences config theme 設定",
                shortcut: "Ctrl+,",
            },
            PaletteCommand {
                id: PaletteCommandId::OpenKeyboardGuide,
                category: app,
                title: t.cmd_keyboard_guide().to_string(),
                keywords: "help shortcuts keybindings guide ヘルプ ショートカット",
                shortcut: t.pick("Hold Ctrl", "Ctrl 長押し", "长按 Ctrl", "Ctrl 길게 누르기"),
            },
            PaletteCommand {
                id: PaletteCommandId::AdjustFontSize(1),
                category: view,
                title: t.cmd_font_larger().to_string(),
                keywords: "font size larger bigger zoom text フォント 文字 大きく 拡大 字体 글꼴",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::AdjustFontSize(-1),
                category: view,
                title: t.cmd_font_smaller().to_string(),
                keywords: "font size smaller zoom text フォント 文字 小さく 縮小 字体 글꼴",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::ResetFontSize,
                category: view,
                title: t.cmd_font_reset().to_string(),
                keywords: "font size default reset フォント 文字 標準 リセット 字体 글꼴",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(820, 540),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (820×540)",
                    t.pick("Compact", "コンパクト", "紧凑", "작게")
                ),
                keywords: "window ui size compact small ウィンドウ 大きさ サイズ 小 窗口 창 크기",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(1060, 680),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (1060×680)",
                    t.pick("Standard", "標準", "标准", "표준")
                ),
                keywords: "window ui size standard default medium ウィンドウ 大きさ サイズ 標準 窗口 창 크기",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(1260, 780),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (1260×780)",
                    t.pick("Wide", "ワイド", "宽屏", "넓게")
                ),
                keywords: "window ui size wide large ウィンドウ 大きさ サイズ 広 窗口 창 크기",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetWindowSize(1440, 880),
                category: view,
                title: format!(
                    "{sz_prefix}: {} (1440×880)",
                    t.pick("Large", "特大", "超大", "크게")
                ),
                keywords: "window ui size large big xl ウィンドウ 大きさ サイズ 大 窗口 창 크기",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("auto"),
                category: lang_cat,
                title: format!("{lang_prefix}: {}", t.pick("Auto (OS)", "自動 (OS)", "自动 (系统)", "자동 (OS)")),
                keywords: "language locale auto 言語 自動 语言 언어",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("en"),
                category: lang_cat,
                title: format!("{lang_prefix}: English"),
                keywords: "language english en 英語 言語",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("ja"),
                category: lang_cat,
                title: format!("{lang_prefix}: 日本語 (Japanese)"),
                keywords: "language japanese ja nihongo 日本語 言語",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("zh"),
                category: lang_cat,
                title: format!("{lang_prefix}: 中文 (Chinese)"),
                keywords: "language chinese zh zhongwen 中国語 中文 言語",
                shortcut: "",
            },
            PaletteCommand {
                id: PaletteCommandId::SetLanguage("ko"),
                category: lang_cat,
                title: format!("{lang_prefix}: 한국어 (Korean)"),
                keywords: "language korean ko hanguk 韓国語 한국어 言語",
                shortcut: "",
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

    pub(crate) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
        } else if self.pending_discard.is_none()
            && self.pending_purge.is_none()
            && self.insert_picker.is_none()
            && self.bundle_view.is_none()
        {
            self.open_palette(None, String::new(), window, cx);
        }
    }

    pub(crate) fn open_palette(
        &mut self,
        folder: Option<FolderPrompt>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.l10n();
        let input = cx.new(|cx| {
            let input = InputState::new(window, cx).default_value(text.clone());
            match folder {
                Some(_) => input.placeholder(t.pick("Folder name", "フォルダー名", "文件夹名称", "폴더 이름")),
                None => input.placeholder(t.palette_placeholder()).clean_on_escape(),
            }
        });

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.sync_palette_query(window, cx),
                InputEvent::PressEnter { .. } => {
                    this.execute_selected_palette_command(window, cx);
                }
                _ => {}
            },
        );
        let composing = follow_composing(&input, window, cx, |this, w, cx| this.sync_palette_query(w, cx));

        self.keybind_overlay_open = false;
        self.keybind_overlay_pinned = false;

        let fh = input.focus_handle(cx);
        self.command_palette = Some(CommandPaletteState {
            restore: window.focused(cx).unwrap_or_else(|| self.search_input.focus_handle(cx)),
            folder,
            input: input.clone(),
            query: text,
            selected_idx: 0,
            scroll: ScrollHandle::new(),
            _sub: Subscription::join(sub, composing),
        });
        window.focus(&fh, cx);
        input.update(cx, |input, cx| input.select_all(window, cx));
        cx.notify();
    }

    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.command_palette.take() {
            window.focus(&palette.restore, cx);
            cx.notify();
        }
    }

    pub(crate) fn move_palette_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.filtered_palette_commands().len();
        if len == 0 {
            return;
        }
        if let Some(pal) = &mut self.command_palette {
            let next = if delta >= 0 {
                (pal.selected_idx + delta as usize) % len
            } else {
                let step = (-delta) as usize % len;
                (pal.selected_idx + len - step) % len
            };
            pal.selected_idx = next;
            pal.scroll.scroll_to_item(next);
            cx.notify();
        }
    }

    fn sync_palette_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pal) = &mut self.command_palette else { return };
        let typed = search_text(&pal.input, &pal.query, window, cx);
        if pal.query != typed.as_ref() {
            pal.query = typed.to_string();
            pal.selected_idx = 0;
            pal.scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    pub(crate) fn execute_selected_palette_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // InputEvent::Change may still be queued after fast typing.
        self.sync_palette_query(window, cx);
        let Some(pal) = &self.command_palette else { return };
        let idx = pal.selected_idx;
        let cmds = self.filtered_palette_commands();
        if let Some(cmd) = cmds.get(idx) {
            let id = cmd.id;
            self.execute_palette_command(id, window, cx);
        }
    }

    pub(crate) fn execute_palette_command(
        &mut self,
        id: PaletteCommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.command_palette.as_ref().map(|p| p.query.trim().to_owned()).unwrap_or_default();
        self.close_command_palette(window, cx);
        if !matches!(id, PaletteCommandId::Folder(_)) {
            self.recent_palette_commands.retain(|r| *r != id);
            self.recent_palette_commands.insert(0, id);
            self.recent_palette_commands.truncate(6);
        }

        match id {
            PaletteCommandId::Folder(step) => self.run_folder_step(step, typed, window, cx),
            PaletteCommandId::OpenReaderView if self.app.category == CategoryTab::Files => self.view_selected(window, cx),
            // For a copied picture this opens the text that was read in it.
            PaletteCommandId::OpenReaderView => self.open_reader_view(window, cx),
            PaletteCommandId::PasteSelected => {
                self.activate_selected(PasteStrategy::Auto, window, cx);
            }
            PaletteCommandId::CopyOnlySelected => {
                self.activate_selected(PasteStrategy::CopyOnly, window, cx);
            }
            PaletteCommandId::SelectRow => self.select_current(window, cx),
            PaletteCommandId::EditSelected => {
                self.edit_selected(&crate::EditSelected, window, cx);
            }
            PaletteCommandId::OpenExternalEditor => {
                self.open_in_external_editor(window, cx);
            }
            PaletteCommandId::SaveToFile => {
                self.save_current_to_file(cx);
            }
            PaletteCommandId::TogglePin => {
                self.toggle_pin(&crate::TogglePin, window, cx);
            }
            PaletteCommandId::DeleteSelected => {
                self.delete_selected(&crate::DeleteSelected, window, cx);
            }
            PaletteCommandId::OpenSelectedUrl => {
                self.open_selected_url(&crate::OpenSelectedUrl, window, cx);
            }
            PaletteCommandId::PreviewLink => {
                self.preview_link(&crate::PreviewLink, window, cx);
            }
            PaletteCommandId::NewHistoryRecord => {
                self.open_new_history_form(window, cx);
            }
            PaletteCommandId::NewSnippet => {
                self.open_new_snippet_form(window, cx);
            }
            PaletteCommandId::NewSecret => {
                self.open_new_secret_form(window, cx);
            }
            PaletteCommandId::CreateAgentBundle => {
                self.create_bundle_action(&crate::CreateBundle, window, cx);
            }
            PaletteCommandId::OpenBundles => {
                self.open_bundles(&crate::OpenBundles, window, cx);
            }
            PaletteCommandId::PromotePrompt => {
                self.promote_prompt_action(&crate::PromotePrompt, window, cx);
            }
            PaletteCommandId::GrabScreenText => {
                self.grab_screen_text_action(&crate::GrabScreenText, window, cx);
            }
            PaletteCommandId::PickColor => {
                self.pick_color_action(&crate::PickColor, window, cx);
            }
            PaletteCommandId::ToggleDetail => self.switch_view(cx),
            PaletteCommandId::ToggleCompactMode => {
                self.toggle_compact_mode(&crate::ToggleCompactMode, window, cx);
            }
            PaletteCommandId::ToggleExpandPreview => {
                self.toggle_expand_preview(&crate::ToggleExpandPreview, window, cx);
            }
            PaletteCommandId::CycleScope => {
                self.cycle_scope(&crate::CycleScope, window, cx);
            }
            PaletteCommandId::ToggleIncognito => self.toggle_recording(cx),
            PaletteCommandId::SyncNow => self.trigger_sync_now_action(cx),
            PaletteCommandId::OpenSettings => {
                self.toggle_settings(&crate::OpenSettings, window, cx);
            }
            PaletteCommandId::OpenKeyboardGuide => {
                self.toggle_keybind_overlay(cx);
            }
            PaletteCommandId::AdjustFontSize(delta) => {
                let next = (self.app.config.ui.clamped_font_size() + delta as f32).clamp(
                    kopipe_core::UiConfig::MIN_FONT_SIZE,
                    kopipe_core::UiConfig::MAX_FONT_SIZE,
                );
                let saved = self.edit_config(|cfg| cfg.ui.font_size = next);
                self.set_preview_font_size(next, window, cx);
                self.toast_saved(saved, format!("{}: {}px", self.l10n().font_size_title(), next.round() as u32), cx);
            }
            PaletteCommandId::ResetFontSize => {
                let default_sz = kopipe_core::UiConfig::DEFAULT_FONT_SIZE;
                let saved = self.edit_config(|cfg| cfg.ui.font_size = default_sz);
                self.set_preview_font_size(default_sz, window, cx);
                self.toast_saved(saved, format!("{}: {}px", self.l10n().font_size_title(), default_sz as u32), cx);
            }
            PaletteCommandId::SetWindowSize(w, h) => {
                let wf = w as f32;
                let hf = h as f32;
                let saved = self.edit_config(|cfg| (cfg.ui.width, cfg.ui.height) = (wf, hf));
                self.set_preview_window_size(wf, hf, cx);
                self.toast_saved(saved, format!("{}: {w}×{h}", self.l10n().window_size_title()), cx);
            }
            PaletteCommandId::SwitchTab(tab) => {
                self.settings_open = false;
                self.reader_view = None;
                self.switch_to_tab(tab, window, cx);
            }
            PaletteCommandId::SetLanguage(code) => {
                let saved = self.edit_config(|cfg| cfg.ui.language = code.to_string());
                self.toast_saved(saved, format!("{}: {code}", self.l10n().language_title()), cx);
            }
        }
    }

    pub(crate) fn trigger_sync_now_action(&mut self, cx: &mut Context<Self>) {
        let t = self.l10n();
        self.show_toast(
            t.pick(
                "Syncing via Tailscale...",
                "Tailscale 経由で同期中...",
                "正在通过 Tailscale 同步...",
                "Tailscale로 동기화 중...",
            ),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    let sync_res = backend::trigger_sync_now();
                    let refreshed = if sync_res.is_ok() {
                        Some(backend::load_initial_data())
                    } else {
                        None
                    };
                    (sync_res, refreshed)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let t = this.l10n();
                match result {
                    (Ok(summary), refreshed) => {
                        if let Some(data) = refreshed {
                            this.daemon_status = data.status;
                            this.app.load_history(data.hostname, data.items, data.snippets);
                            this.refresh_history_search(cx);
                            this.scroll_list_to_selected();
                        }
                        let msg = match t.0 {
                            kopipe_core::UiLanguage::En => format!(
                                "Synced with {} (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                            kopipe_core::UiLanguage::Ja => format!(
                                "{} と同期しました (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                            kopipe_core::UiLanguage::Zh => format!(
                                "已与 {} 同步 (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                            kopipe_core::UiLanguage::Ko => format!(
                                "{} 동기화 완료 (↑{} ↓{})",
                                summary.hub, summary.pushed_events, summary.pulled_events
                            ),
                        };
                        this.show_toast(msg, cx);
                        if this.settings_open
                            && this.settings_section == crate::settings_view::SettingsSection::Sync
                        {
                            this.refresh_sync_dashboard(cx);
                        }
                    }
                    (Err(err), _) => {
                        let prefix = t.pick(
                            "Sync failed",
                            "同期に失敗しました",
                            "同步失败",
                            "동기화 실패",
                        );
                        this.show_toast(format!("{prefix}: {err}"), cx);
                        if this.settings_open
                            && this.settings_section == crate::settings_view::SettingsSection::Sync
                        {
                            this.refresh_sync_dashboard(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn edit_config(&mut self, edit: impl Fn(&mut KopipeConfig)) -> anyhow::Result<()> {
        let mut config = self.app.config.clone();
        edit(&mut config);
        backend::save_and_reload_config(&self.app.config, &config)?;
        self.app.config = config;
        edit(&mut self.settings_draft);
        Ok(())
    }

    fn toast_saved(&mut self, saved: anyhow::Result<()>, done: String, cx: &mut Context<Self>) {
        let message = match saved {
            Ok(()) => done,
            Err(err) => self.config_save_failed(&err),
        };
        self.show_toast(message, cx);
    }

    pub(crate) fn config_save_failed(&self, err: &anyhow::Error) -> String {
        format!("{}: {err}", self.l10n().pick("Settings not saved", "設定を保存できません", "设置未保存", "설정을 저장하지 못했습니다"))
    }

    pub(crate) fn render_command_palette_overlay(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let pal = self.command_palette.as_ref()?;
        let palette = &self.palette;
        let t = self.l10n();
        let cmds = self.filtered_palette_commands();
        let shown_count = cmds.len();
        let total_count = if pal.folder.is_some() {
            shown_count
        } else {
            self.build_palette_commands().len()
        };
        let selected_idx = pal.selected_idx.min(shown_count.saturating_sub(1));
        let romaji = self.app.config.features.romaji_search;
        let query = pal.query.clone();
        let hover_bg = crate::hex_alpha(palette.selection_bg, 0.45);
        let duplicate_folder = pal.folder.is_some() && self.app.folder_named(pal.query.trim()).is_some();
        let rows: Vec<AnyElement> = cmds
            .into_iter()
            .enumerate()
            .map(|(idx, cmd)| {
                let is_sel = idx == selected_idx;
                let cmd_id = cmd.id;
                let is_active = self.palette_command_active(cmd_id);
                let title_el = if !query.trim().is_empty() {
                    highlight::match_text(cmd.title, &query, palette, romaji, is_sel)
                } else {
                    cmd.title.into_any_element()
                };
                div()
                    .id(("palette-cmd-row", idx))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(if is_sel {
                        self.selection_alpha()
                    } else {
                        rgba(0x00000000)
                    })
                    .when(!is_sel, |el| el.hover(move |s| s.bg(hover_bg)))
                    .border_l_2()
                    .border_color(if is_sel {
                        rgb(palette.accent)
                    } else {
                        rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.execute_palette_command(cmd_id, window, cx);
                    }))
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .w(px(20.0))
                                    .text_sm()
                                    .text_color(self.choice_color(cmd_id).unwrap_or(rgb(if is_sel {
                                        palette.selection_fg
                                    } else {
                                        palette.accent
                                    })))
                                    .child(icons::palette_command_icon(cmd_id)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(if is_sel {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_sel {
                                        rgb(palette.selection_fg)
                                    } else {
                                        rgb(palette.foreground)
                                    })
                                    .child(title_el),
                            )
                            .when(is_active, |el| {
                                el.child(icons::icon_glyph(icons::CHECK, rgb(palette.accent)))
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1p5()
                            .when(!cmd.category.is_empty(), |el| {
                                el.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(crate::hex_alpha(palette.surface, 0.85))
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(cmd.category),
                                )
                            })
                            .when(!cmd.shortcut.is_empty(), |el| {
                                el.child(crate::chrome::kbd_chip(cmd.shortcut, false, palette))
                            }),
                    )
                    .into_any_element()
            })
            .collect();

        let empty_rows = rows.is_empty();
        let nav_hint = if shown_count > 1 {
            "↑/↓ · Enter · Esc"
        } else {
            "Enter · Esc"
        };

        Some(
            div()
                .id("command-palette-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .pt_8()
                .px_4()
                .pb_4()
                .flex()
                .items_start()
                .justify_center()
                .bg(rgba(0x000000A8))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_command_palette(window, cx);
                }))
                .child(
                    div()
                        .id("command-palette-card")
                        .v_flex()
                        .w(px(552.0))
                        .max_w_full()
                        .max_h(px(480.0))
                        .p_3()
                        .gap_2()
                        .rounded_xl()
                        .bg(rgb(palette.background))
                        .border_1()
                        .border_color(rgb(palette.accent))
                        .shadow_lg()
                        .text_color(rgb(palette.foreground))
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                        })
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
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.accent))
                                        .child(icons::icon_glyph(
                                            if pal.folder.is_some() { icons::FOLDER } else { icons::COMMAND },
                                            rgb(palette.accent),
                                        ))
                                        .child(match pal.folder {
                                            Some(prompt) => self.folder_prompt_title(prompt),
                                            None => t.palette_title().to_owned(),
                                        })
                                        .when(pal.folder.is_none(), |el| {
                                            el.child(
                                                div()
                                                    .font_weight(FontWeight::NORMAL)
                                                    .text_color(rgb(palette.muted))
                                                    .child(format!("{shown_count}/{total_count}")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.muted))
                                        .child(nav_hint),
                                ),
                        )
                        .child(
                            div()
                                .key_context("KopipePaletteInput")
                                .child(Input::new(&pal.input).id("kopipe-palette-input")),
                        )
                        .child(
                            div()
                                .id("palette-list-scroll")
                                .track_scroll(&pal.scroll)
                                .v_flex()
                                .flex_1()
                                .min_h_0()
                                .max_h(px(360.0))
                                .overflow_y_scroll()
                                .gap_0p5()
                                .when(empty_rows, |el| {
                                    el.p_4().v_flex().gap_1p5().items_center().justify_center().child(
                                        icons::icon_glyph(
                                            if duplicate_folder { icons::WARN } else { icons::SEARCH },
                                            rgb(if duplicate_folder { palette.warning() } else { palette.muted }),
                                        )
                                        .text_lg(),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(if duplicate_folder { palette.warning() } else { palette.muted }))
                                            .child(match pal.folder {
                                                Some(prompt) => self.folder_prompt_hint(prompt, &pal.query),
                                                None => t.palette_no_match(),
                                            }),
                                    )
                                    .when(pal.folder.is_none() && !pal.query.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(crate::chrome::kbd_chip("Esc", false, palette))
                                                .child(t.pick("Clear filter", "絞り込みをクリア", "清空筛选", "필터 지우기")),
                                        )
                                    })
                                })
                                .children(rows),
                        ),
                ),
        )
    }
}
