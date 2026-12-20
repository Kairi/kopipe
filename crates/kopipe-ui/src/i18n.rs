use kopipe_core::UiLanguage;

/// Lightweight, zero-overhead 4-language (EN / JA / ZH / KO) localization helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct L10n(pub UiLanguage);

impl L10n {
    pub fn pick(self, en: &'static str, ja: &'static str, zh: &'static str, ko: &'static str) -> &'static str {
        match self.0 {
            UiLanguage::En => en,
            UiLanguage::Ja => ja,
            UiLanguage::Zh => zh,
            UiLanguage::Ko => ko,
        }
    }

    pub fn search_placeholder(self) -> &'static str {
        self.pick(
            "Search history & snippets (Romaji / Pinyin / Romaja & reverse IME)...",
            "履歴・スニペットを検索（ローマ字・逆変換・app: フィルタ対応）...",
            "搜索历史与片段（支持拼音 / 反向匹配 / app: 筛选）...",
            "기록 및 스니펫 검색 (로마자·두벌식 역변환·app: 필터 지원)...",
        )
    }

    pub fn tab_label(self, id: &str) -> &'static str {
        match id {
            "all" => self.pick("All", "すべて", "全部", "전체"),
            "pinned" => self.pick("Pinned", "ピン留め", "置顶", "고정"),
            "snippets" => self.pick("Snippets", "スニペット", "片段", "스니펫"),
            "prompts" => self.pick("Prompts", "プロンプト", "提示词", "프롬프트"),
            "timeline" => self.pick("Timeline", "タイムライン", "时间线", "타임라인"),
            "text" => self.pick("Text", "テキスト", "文本", "텍스트"),
            "images" => self.pick("Images", "画像", "图片", "이미지"),
            "links" => self.pick("Links", "リンク", "链接", "링크"),
            "files" => self.pick("Files", "ファイル", "文件", "파일"),
            "shell" => self.pick("Shell", "シェル", "终端", "셸"),
            "colors" => self.pick("Colors", "カラー", "颜色", "색상"),
            "secrets" => self.pick("Secrets", "シークレット", "密钥", "시크릿"),
            "trash" => self.pick("Trash", "ゴミ箱", "回收站", "휴지통"),
            _ => self.pick("Tab", "タブ", "标签", "탭"),
        }
    }

    pub fn scope_global(self) -> &'static str {
        self.pick("Scope: Global", "範囲: すべて", "范围: 全局", "범위: 전체")
    }

    pub fn scope_app_prefix(self) -> &'static str {
        self.pick("Scope: App", "範囲: アプリ", "范围: 应用", "범위: 앱")
    }

    pub fn release_alt_to_paste(self) -> &'static str {
        self.pick(
            "Release Alt to paste",
            "Alt を離して貼付",
            "松开 Alt 粘贴",
            "Alt 키를 떼어 붙여넣기",
        )
    }

    pub fn settings_title(self) -> &'static str {
        self.pick("Settings", "設定", "设置", "설정")
    }

    pub fn unsaved_changes(self) -> &'static str {
        self.pick("Unsaved changes", "未保存の変更あり", "有未保存的更改", "저장되지 않은 변경 사항")
    }

    pub fn save_and_apply(self) -> &'static str {
        self.pick("Save & Apply", "保存して適用", "保存并应用", "저장 및 적용")
    }

    pub fn reset_defaults(self) -> &'static str {
        self.pick("Reset Defaults", "初期値に戻す", "恢复默认", "기본값 복원")
    }

    pub fn close(self) -> &'static str {
        self.pick("Close", "閉じる", "关闭", "닫기")
    }

    pub fn language_title(self) -> &'static str {
        self.pick("Language", "表示言語", "界面语言", "표시 언어")
    }

    pub fn language_desc(self) -> &'static str {
        self.pick(
            "Choose UI language (Auto follows OS locale: English, Japanese, Chinese, Korean).",
            "UI の表示言語を選択します（Auto は OS のロケールに自動追従します）。",
            "选择界面显示语言（Auto 将自动跟随系统语言：英文 / 日文 / 中文 / 韩文）。",
            "UI 표시 언어를 선택합니다 (Auto는 OS 로캘을 자동으로 따릅니다).",
        )
    }

    pub fn settings_section_label(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick("Appearance", "外観・言語", "外观与语言", "외관 및 언어"),
            1 => self.pick("Tabs & Layout", "タブ・レイアウト", "标签与布局", "탭 및 레이아웃"),
            2 => self.pick("Features", "機能", "功能", "기능"),
            3 => self.pick("Privacy & Secrets", "プライバシー・機密", "隐私与密钥", "개인정보 및 시크릿"),
            4 => self.pick("Agent & MCP", "Agent・MCP", "Agent 与 MCP", "Agent 및 MCP"),
            _ => self.pick("History & Paste", "履歴・ペースト", "历史与粘贴", "기록 및 붙여넣기"),
        }
    }

    pub fn help_title(self) -> &'static str {
        self.pick(
            "kopipe Keyboard Guide",
            "kopipe キーボードガイド",
            "kopipe 快捷键指南",
            "kopipe 단축키 가이드",
        )
    }

    pub fn help_hint(self) -> &'static str {
        self.pick(
            "Hold Ctrl (500ms) or click ?",
            "Ctrl 長押し (500ms) または ? ボタン",
            "长按 Ctrl (500ms) 或点击 ?",
            "Ctrl 길게 누르기 (500ms) 또는 ? 클릭",
        )
    }

    pub fn help_close_pinned(self) -> &'static str {
        self.pick(
            "Click outside or press Esc to close",
            "枠外クリックまたは Esc で閉じる",
            "点击空白处或按 Esc 关闭",
            "바깥쪽 클릭 또는 Esc로 닫기",
        )
    }

    pub fn help_close_release(self) -> &'static str {
        self.pick(
            "Release Ctrl to close",
            "Ctrl を離すと閉じます",
            "松开 Ctrl 关闭",
            "Ctrl 키를 떼면 닫힙니다",
        )
    }

    pub fn help_sec_nav(self) -> &'static str {
        self.pick("Navigation & Paste", "移動・ペースト", "导航与粘贴", "이동 및 붙여넣기")
    }

    pub fn help_sec_search(self) -> &'static str {
        self.pick(
            "Tabs & Bidirectional Search",
            "タブ・双方向検索",
            "标签与双向搜索",
            "탭 및 양방향 검색",
        )
    }

    pub fn help_sec_agent(self) -> &'static str {
        self.pick(
            "Agent, Edit & Tools",
            "Agent・編集・ツール",
            "Agent、编辑与工具",
            "Agent·편집·도구",
        )
    }

    pub fn add_history_header(self) -> &'static str {
        self.pick(
            "Add History Record — Multi-line (Enter for newline · Ctrl+Enter to save)",
            "履歴レコードを追加 — 複数行対応（Enter で改行 · Ctrl+Enter で保存）",
            "添加历史记录 — 多行编辑（Enter 换行 · Ctrl+Enter 保存）",
            "기록 추가 — 여러 줄 편집 (Enter 줄바꿈 · Ctrl+Enter 저장)",
        )
    }

    pub fn save_record(self) -> &'static str {
        self.pick("Save Record", "レコード保存", "保存记录", "기록 저장")
    }

    pub fn cancel_esc(self) -> &'static str {
        self.pick("Cancel (Esc)", "キャンセル (Esc)", "取消 (Esc)", "취소 (Esc)")
    }

    pub fn save_file(self) -> &'static str {
        self.pick("Save File", "ファイル保存", "保存文件", "파일 저장")
    }

    pub fn copy_single_line(self) -> &'static str {
        self.pick("Copy Single-line", "1行コピー", "单行复制", "한 줄 복사")
    }

    pub fn bundle_btn(self) -> &'static str {
        self.pick("Bundle (Ctrl+B)", "バンドル (Ctrl+B)", "打包上下文 (Ctrl+B)", "번들 (Ctrl+B)")
    }

    pub fn promote_template(self) -> &'static str {
        self.pick("Promote Template", "テンプレ化", "转为模板", "템플릿화")
    }

    pub fn allow_once(self) -> &'static str {
        self.pick("Allow Once", "今回のみ許可", "仅允许一次", "한 번만 허용")
    }

    pub fn allow_15m(self) -> &'static str {
        self.pick("Allow 15m", "15分間許可", "允许 15 分钟", "15분 허용")
    }

    pub fn allow_command(self) -> &'static str {
        self.pick("Allow Command", "このコマンドのみ", "仅允许此命令", "이 명령만 허용")
    }

    pub fn allow_session(self) -> &'static str {
        self.pick("Allow Session", "セッション中許可", "本次会话允许", "세션 동안 허용")
    }

    pub fn deny(self) -> &'static str {
        self.pick("Deny", "拒否", "拒绝", "거부")
    }

    pub fn reader_badge(self) -> &'static str {
        self.pick("READER VIEW", "閲覧モード", "阅读模式", "읽기 모드")
    }

    pub fn reader_btn(self) -> &'static str {
        self.pick("Read (Ctrl+R)", "長文閲覧 (Ctrl+R)", "阅读视图 (Ctrl+R)", "읽기 모드 (Ctrl+R)")
    }

    pub fn reader_search_placeholder(self) -> &'static str {
        self.pick(
            "Find in text... (Enter to jump, n/N next/prev, Esc to close)",
            "テキスト内を検索...（Enter で移動、n/N で次/前、Esc で閉じる）",
            "在文本中查找...（Enter 跳转，n/N 下一个/上一个，Esc 关闭）",
            "텍스트 내 검색... (Enter 이동, n/N 다음/이전, Esc 닫기)",
        )
    }

    pub fn palette_title(self) -> &'static str {
        self.pick("Command Palette", "コマンドパレット", "命令面板", "명령 팔레트")
    }

    pub fn palette_placeholder(self) -> &'static str {
        self.pick(
            "Type a command (e.g. reader, ocr, bundle, language, settings)...",
            "コマンドを検索（例: 長文, reader, ocr, bundle, 日本語, 設定）...",
            "输入命令（例如: reader, ocr, bundle, 中文, 设置）...",
            "명령어 입력 (예: reader, ocr, bundle, 한국어, 설정)...",
        )
    }

    pub fn palette_no_match(self) -> &'static str {
        self.pick("No matching commands", "一致するコマンドがありません", "没有匹配的命令", "일치하는 명령이 없습니다")
    }

    pub fn cmd_reader_view(self) -> &'static str {
        self.pick(
            "Open Reader View (Keyboard-only long text)",
            "長文リーダー (Viewモード) を開く",
            "打开阅读模式（纯键盘阅读长文本）",
            "읽기 모드 열기 (키보드 전용 긴 텍스트)",
        )
    }

    pub fn cmd_paste_selected(self) -> &'static str {
        self.pick("Paste Selected Item", "選択アイテムをペースト", "粘贴所选项目", "선택 항목 붙여넣기")
    }

    pub fn cmd_copy_only(self) -> &'static str {
        self.pick("Copy Selected Item (No Paste)", "選択アイテムをコピーのみ", "仅复制所选项目", "선택 항목 복사만 하기")
    }

    pub fn cmd_edit_inline(self) -> &'static str {
        self.pick("Edit Selected Inline", "選択アイテムをインライン編集", "行内编辑所选项目", "선택 항목 인라인 편집")
    }

    pub fn cmd_external_editor(self) -> &'static str {
        self.pick("Open in External $EDITOR", "外部エディタ ($EDITOR) で開く", "在外部编辑器中打开", "외부 편집기($EDITOR)로 열기")
    }

    pub fn cmd_save_file(self) -> &'static str {
        self.pick("Save Selected to File", "選択アイテムをファイル保存", "保存所选项目到文件", "선택 항목 파일로 저장")
    }

    pub fn cmd_toggle_pin(self) -> &'static str {
        self.pick("Toggle Pin", "ピン留めを切り替え", "切换置顶", "고정 전환")
    }

    pub fn cmd_delete_item(self) -> &'static str {
        self.pick("Move Selected to Trash", "選択アイテムをゴミ箱へ", "移至回收站", "선택 항목 휴지통으로 이동")
    }

    pub fn cmd_open_url(self) -> &'static str {
        self.pick("Open Selected URL in Browser", "選択 URL をブラウザで開く", "在浏览器中打开链接", "선택 URL 브라우저로 열기")
    }

    pub fn cmd_new_history(self) -> &'static str {
        self.pick("Add New History Record (Multi-line)", "履歴レコードを追加（複数行）", "添加新历史记录（多行）", "새 기록 추가 (여러 줄)")
    }

    pub fn cmd_new_snippet(self) -> &'static str {
        self.pick("Add New Snippet Template", "スニペットを新規作成", "新建片段模板", "새 스니펫 템플릿 추가")
    }

    pub fn cmd_new_secret(self) -> &'static str {
        self.pick("Add New Secret to Vault", "シークレットを Vault に追加", "添加新密钥到保险库", "볼트에 새 시크릿 추가")
    }

    pub fn cmd_agent_bundle(self) -> &'static str {
        self.pick("Create Agent Context Bundle (MCP)", "Agent コンテキストバンドルを作成 (MCP)", "创建 Agent 上下文包 (MCP)", "Agent 컨텍스트 번들 생성 (MCP)")
    }

    pub fn cmd_promote_prompt(self) -> &'static str {
        self.pick("Promote Prompt to Template", "プロンプトをテンプレート化", "将提示词转为模板", "프롬프트를 템플릿으로 승격")
    }

    pub fn cmd_screen_ocr(self) -> &'static str {
        self.pick("Grab Screen Text (OCR)", "画面からテキスト抽出 (OCR)", "屏幕文字识别 (OCR)", "화면 텍스트 추출 (OCR)")
    }

    pub fn cmd_pick_color(self) -> &'static str {
        self.pick("Pick Screen Color", "画面からカラーを取得", "屏幕取色器", "화면 색상 추출")
    }

    pub fn cmd_expand_preview(self) -> &'static str {
        self.pick("Toggle Expanded Preview", "拡大プレビューを切り替え", "切换全屏预览", "확대 미리보기 전환")
    }

    pub fn cmd_compact_mode(self) -> &'static str {
        self.pick("Toggle Compact Mode", "コンパクト表示を切り替え", "切换紧凑模式", "컴팩트 모드 전환")
    }

    pub fn cmd_cycle_scope(self) -> &'static str {
        self.pick("Cycle Scope (Global / App)", "検索範囲を切り替え (全体 / アプリ)", "切换搜索范围（全局 / 应用）", "검색 범위 전환 (전체 / 앱)")
    }

    pub fn cmd_pause_recording(self) -> &'static str {
        self.pick("Pause Recording (Incognito)", "記録を一時停止（シークレットモード）", "暂停记录（隐私模式）", "기록 일시 중지 (시크릿 모드)")
    }

    pub fn cmd_resume_recording(self) -> &'static str {
        self.pick("Resume Recording", "クリップボード記録を再開", "恢复记录", "기록 재개")
    }

    pub fn cmd_open_settings(self) -> &'static str {
        self.pick("Open Settings", "設定を開く", "打开设置", "설정 열기")
    }

    pub fn cmd_keyboard_guide(self) -> &'static str {
        self.pick("Open Keyboard Guide", "キーボードガイドを開く", "打开快捷键指南", "단축키 가이드 열기")
    }

    pub fn cmd_tab_prefix(self) -> &'static str {
        self.pick("Go to Tab", "タブ移動", "切换标签", "탭 이동")
    }
}
