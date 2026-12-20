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
}
