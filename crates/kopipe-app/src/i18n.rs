mod common;
mod onboarding;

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

    pub fn recording_status(self, status: crate::backend::DaemonStatus) -> &'static str {
        use crate::backend::DaemonStatus::*;
        match status {
            Live => self.pick("Recording", "記録中", "记录中", "기록 중"),
            Paused => self.pick("Paused", "一時停止", "已暂停", "일시 정지"),
            Offline => self.pick("Offline", "未接続", "未连接", "연결 안 됨"),
            Failed(_) => self.pick("Recording failed", "記録エラー", "记录失败", "기록 실패"),
        }
    }

    pub fn content_kind(self, kind: kopipe_core::ContentKind) -> &'static str {
        use kopipe_core::ContentKind::*;
        match kind {
            Text => self.tab_label("text"),
            Url => "URL",
            Code => self.pick("Code", "コード", "代码", "코드"),
            Image => self.pick("Image", "画像", "图片", "이미지"),
            File => self.pick("File", "ファイル", "文件", "파일"),
            Color => self.pick("Color", "カラー", "颜色", "색상"),
        }
    }

    pub fn use_count(self, n: u64) -> String {
        match self.0 {
            UiLanguage::En if n == 1 => "1 use".into(),
            UiLanguage::En => format!("{n} uses"),
            UiLanguage::Ja => format!("使用 {n} 回"),
            UiLanguage::Zh => format!("使用 {n} 次"),
            UiLanguage::Ko => format!("{n}회 사용"),
        }
    }

    pub fn relative_time(self, now: i64, then: i64) -> String {
        let secs = now.saturating_sub(then) / 1000;
        let (n, suffix) = match secs {
            ..10 => return self.pick("just now", "たった今", "刚刚", "방금").into(),
            10..60 => (secs, self.pick("s ago", "秒前", "秒前", "초 전")),
            60..3600 => (secs / 60, self.pick("m ago", "分前", "分钟前", "분 전")),
            3600..86400 => (secs / 3600, self.pick("h ago", "時間前", "小时前", "시간 전")),
            _ => (secs / 86400, self.pick("d ago", "日前", "天前", "일 전")),
        };
        format!("{n}{suffix}")
    }

    pub fn secret_expiry(self, pinned: bool, expires: Option<i64>, now: i64) -> String {
        if pinned {
            return self.tab_label("pinned").into();
        }
        let Some(ts) = expires else {
            return self.pick("No expiry", "期限なし", "永不过期", "만료 없음").into();
        };
        let remaining = ts.saturating_sub(now);
        if remaining <= 0 {
            return self.pick("Expired", "期限切れ", "已过期", "만료됨").into();
        }
        let minutes = (remaining - 1) / 60_000 + 1;
        let (n, unit) = if minutes < 60 {
            (minutes, self.pick("m", "分", "分钟", "분"))
        } else {
            ((minutes + 59) / 60, self.pick("h", "時間", "小时", "시간"))
        };
        match self.0 {
            UiLanguage::En => format!("Expires in ~{n}{unit}"),
            UiLanguage::Ja => format!("残り約{n}{unit}"),
            UiLanguage::Zh => format!("约{n}{unit}后过期"),
            UiLanguage::Ko => format!("약 {n}{unit} 남음"),
        }
    }

    pub fn text_size(self, lines: usize, chars: usize) -> String {
        match self.0 {
            UiLanguage::En => {
                let line = if lines == 1 { "line" } else { "lines" };
                let character = if chars == 1 { "char" } else { "chars" };
                format!("{lines} {line} · {chars} {character}")
            }
            UiLanguage::Ja => format!("{lines} 行 · {chars} 文字"),
            UiLanguage::Zh => format!("{lines} 行 · {chars} 个字符"),
            UiLanguage::Ko => format!("{lines}줄 · {chars}자"),
        }
    }

    pub fn insert_history(self) -> &'static str {
        self.pick("Insert from history", "履歴から挿入", "从历史插入", "기록에서 삽입")
    }

    pub fn search_placeholder(self) -> &'static str {
        self.pick(
            "Search History and Later…",
            "履歴・後で貼るを検索…",
            "搜索历史和稍后粘贴…",
            "기록 및 나중에 붙여넣기 검색…",
        )
    }

    pub fn tab_label(self, id: &str) -> &'static str {
        match id {
            "all" => self.pick("History", "履歴", "历史", "기록"),
            "later" => self.pick("Later", "後で貼る", "稍后粘贴", "나중에"),
            "pinned" => self.pick("Favorites", "お気に入り", "收藏", "즐겨찾기"),
            "snippets" => self.pick("Snippets", "スニペット", "片段", "스니펫"),
            "prompts" => "AI",
            "timeline" => self.pick("Events", "タイムライン", "时间线", "타임라인"),
            "text" => self.pick("Text", "テキスト", "文本", "텍스트"),
            "images" => self.pick("Images", "画像", "图片", "이미지"),
            "links" => self.pick("URLs", "URL", "链接", "URL"),
            "files" => self.pick("Recent Files", "最近のファイル", "最近文件", "최근 파일"),
            "shell" => self.pick("Commands", "コマンド", "命令", "명령어"),
            "colors" => self.pick("Palette", "パレット", "调色板", "팔레트"),
            "secrets" => self.pick("Keyring", "シークレット", "密钥", "시크릿"),
            "trash" => self.pick("Bin", "ゴミ箱", "回收站", "휴지통"),
            _ => self.pick("Tab", "タブ", "标签", "탭"),
        }
    }

    pub fn scope_global(self) -> &'static str {
        self.pick("Scope: Global", "範囲: すべて", "范围: 全局", "범위: 전체")
    }

    pub fn scope_app_prefix(self) -> &'static str {
        self.pick("Scope: App", "範囲: アプリ", "范围: 应用", "범위: 앱")
    }

    pub fn scope_global_short(self) -> &'static str {
        self.pick("All", "全体", "全局", "전체")
    }

    pub fn scope_app_short(self) -> &'static str {
        self.pick("App", "アプリ", "应用", "앱")
    }

    // Toolbar tooltips
    pub fn tip_search_filters(self) -> &'static str {
        self.pick(
            "Search Filters & Date Syntax (after:, before:, app:, kind:, dir:, len:)",
            "検索フィルタ・日時検索ガイド (after:, before:, app:, kind:, dir:, len:)",
            "搜索筛选与日期语法 (after:, before:, app:, kind:, dir:, len:)",
            "검색 필터 및 날짜 문법 (after:, before:, app:, kind:, dir:, len:)",
        )
    }

    pub fn search_filters_label(self) -> &'static str {
        self.pick("Filters:", "検索構文:", "筛选:", "필터:")
    }

    pub fn all_dirs_label(self) -> &'static str {
        self.pick("All dirs", "全ディレクトリ", "全部目录", "모든 디렉토리")
    }

    pub fn tip_scope(self, key: &str) -> String {
        format!(
            "{} ({key})",
            self.pick(
                "Toggle Scope: Global / Active App",
                "検索範囲を切り替え: すべて / 現在のアプリ",
                "切换搜索范围：全局 / 当前应用",
                "검색 범위 전환: 전체 / 현재 앱",
            )
        )
    }

    pub fn tip_expand(self, key: &str) -> String {
        format!(
            "{} ({key})",
            self.pick(
                "Toggle Expanded Preview",
                "拡大プレビューを切り替え",
                "切换全屏预览",
                "확대 미리보기 전환",
            )
        )
    }

    pub fn tip_compact(self, key: &str) -> String {
        format!(
            "{} ({key})",
            self.pick(
                "Toggle Compact / 2-Pane Mode",
                "コンパクト表示 / 2ペインを切り替え",
                "切换紧凑 / 双栏模式",
                "컴팩트 / 2단 보기 전환",
            )
        )
    }

    pub fn tip_ocr(self) -> &'static str {
        self.pick(
            "Grab Screen Text via OCR (Ctrl+Shift+O)",
            "画面からテキストを抽出 (Ctrl+Shift+O)",
            "屏幕文字识别 OCR (Ctrl+Shift+O)",
            "화면 텍스트 추출 OCR (Ctrl+Shift+O)",
        )
    }

    pub fn tip_palette(self, key: &str) -> String {
        format!(
            "{} ({key} / Ctrl+Space)",
            self.pick("Command Palette", "コマンドパレット", "命令面板", "명령 팔레트")
        )
    }

    pub fn tip_help(self) -> &'static str {
        self.pick(
            "Keyboard Guide (Hold Ctrl)",
            "キーボードガイド (Ctrl 長押し)",
            "快捷键指南 (长按 Ctrl)",
            "단축키 가이드 (Ctrl 길게 누르기)",
        )
    }

    pub fn tip_settings(self, key: &str) -> String {
        format!(
            "{} ({key})",
            self.pick("Settings", "設定を開く", "打开设置", "설정 열기")
        )
    }

    pub fn tip_daemon_status(self) -> &'static str {
        self.pick(
            "Click to toggle Incognito pause/resume",
            "クリックで記録の一時停止 / 再開を切り替え",
            "点击切换隐私模式暂停 / 恢复记录",
            "클릭하여 시크릿 모드 일시 중지 / 재개",
        )
    }

    // Date group separators
    pub fn date_today(self) -> &'static str {
        self.pick("Today", "今日", "今天", "오늘")
    }

    pub fn date_yesterday(self) -> &'static str {
        self.pick("Yesterday", "昨日", "昨天", "어제")
    }

    pub fn date_this_week(self) -> &'static str {
        self.pick("This Week", "今週", "本周", "이번 주")
    }

    pub fn date_earlier(self) -> &'static str {
        self.pick("Earlier", "それ以前", "更早", "이전")
    }

    // Loading & empty states
    pub fn loading_files(self) -> &'static str {
        self.pick(
            "Scanning recent files...",
            "最近のファイルを読み込み中...",
            "正在扫描最近文件...",
            "최근 파일 불러오는 중...",
        )
    }

    pub fn loading_shell(self) -> &'static str {
        self.pick(
            "Loading shell history...",
            "シェル履歴を読み込み中...",
            "正在加载终端历史...",
            "셸 기록 불러오는 중...",
        )
    }

    pub fn loading_secrets(self) -> &'static str {
        self.pick(
            "Loading Keyring…",
            "シークレットを読み込み中...",
            "正在加载密钥保险库...",
            "시크릿 볼트 불러오는 중...",
        )
    }

    pub fn empty_snippets(self, new_key: &str) -> String {
        match self.0 {
            UiLanguage::En => format!("No snippets yet. Press {new_key} to create one."),
            UiLanguage::Ja => format!("スニペットがありません。{new_key} で新規作成できます。"),
            UiLanguage::Zh => format!("暂无片段。按 {new_key} 新建一个。"),
            UiLanguage::Ko => format!("스니펫이 없습니다. {new_key}로 새로 만드세요."),
        }
    }

    pub fn refresh_recording(self) -> &'static str {
        self.pick("Refresh recording status", "記録状態を更新", "刷新记录状态", "기록 상태 새로고침")
    }

    pub fn recorder_hint(self, error: kopipe_ipc::RecorderError) -> &'static str {
        match error {
            kopipe_ipc::RecorderError::MissingDataControl => self.pick(
                "This Wayland session cannot record copies. Use a desktop with clipboard data control and restart the kopipe daemon.",
                "この Wayland 環境ではコピーを記録できません。データコントロールに対応した環境に切り替えて、Kopipe デーモンを再起動してください。",
                "当前 Wayland 会话无法记录复制内容。请切换到支持剪贴板数据控制的桌面，然后重启 kopipe 守护进程。",
                "이 Wayland 환경에서는 복사 내용을 기록할 수 없습니다. 클립보드 데이터 제어를 지원하는 데스크톱으로 전환하고 kopipe 데몬을 다시 시작하세요.",
            ),
            kopipe_ipc::RecorderError::Stopped => self.pick(
                "Recording stopped. Check your desktop session with kopipe doctor and restart the kopipe daemon.",
                "記録が停止しました。kopipe doctor で環境を確認し、Kopipe デーモンを再起動してください。",
                "记录已停止。请运行 kopipe doctor 检查桌面环境，然后重启 kopipe 守护进程。",
                "기록이 중단되었습니다. kopipe doctor로 환경을 확인하고 kopipe 데몬을 다시 시작하세요.",
            ),
        }
    }

    pub fn start_recording(self) -> &'static str {
        self.pick(
            "Run kopipe daemon in a terminal and leave it open. For automatic startup, use kopipe setup instead.",
            "ターミナルで kopipe daemon を実行し、そのまま開いておきます。自動起動を設定する場合は、代わりに kopipe setup を実行します。",
            "在终端运行 kopipe daemon 并保持终端打开。若要设置自动启动，请改用 kopipe setup。",
            "터미널에서 kopipe daemon을 실행하고 터미널을 열어 두세요. 자동 시작을 설정하려면 대신 kopipe setup을 실행하세요.",
        )
    }

    pub fn empty_no_match(self) -> &'static str {
        self.pick(
            "No matching items.",
            "一致する項目がありません。",
            "没有匹配的项目。",
            "일치하는 항목이 없습니다.",
        )
    }

    pub fn empty_files(self) -> &'static str {
        self.pick(
            "No recent files found in ~/Downloads, ~/Desktop, or ~/Pictures.",
            "~/Downloads・~/Desktop・~/Pictures に最近のファイルが見つかりません。",
            "在 ~/Downloads、~/Desktop 或 ~/Pictures 中未找到最近文件。",
            "~/Downloads, ~/Desktop, ~/Pictures에서 최근 파일을 찾지 못했습니다.",
        )
    }

    pub fn empty_shell(self) -> &'static str {
        self.pick(
            "No shell history found (~/.zsh_history, ~/.bash_history, fish_history).",
            "シェル履歴が見つかりません（zsh / bash / fish）。",
            "未找到终端历史记录（zsh / bash / fish）。",
            "셸 기록을 찾을 수 없습니다 (zsh / bash / fish).",
        )
    }

    pub fn empty_secrets(self) -> &'static str {
        self.pick(
            "No secrets. Detected keys can be encrypted here. Previews are masked.",
            "シークレットはありません。検出した鍵は暗号化して保存され、一覧には伏せ字で表示されます。",
            "暂无密钥。检测到的密钥可在此加密保存，预览会隐藏密钥值。",
            "시크릿이 없습니다. 감지된 키는 암호화되어 저장되며 미리보기에서는 가려집니다.",
        )
    }

    pub fn empty_timeline(self) -> &'static str {
        self.pick(
            "No unified timeline entries yet.",
            "タイムラインの項目がまだありません。",
            "暂无时间线记录。",
            "타임라인 항목이 아직 없습니다.",
        )
    }

    // Right pane common action labels
    pub fn open_in_browser(self) -> &'static str {
        self.pick("Open in browser", "ブラウザで開く", "在浏览器中打开", "브라우저에서 열기")
    }

    pub fn restore_btn(self) -> &'static str {
        self.pick(
            "Restore (Ctrl+Enter)",
            "復元 (Ctrl+Enter)",
            "恢复 (Ctrl+Enter)",
            "복원 (Ctrl+Enter)",
        )
    }

    pub fn delete_forever_btn(self) -> &'static str {
        self.pick("Delete Forever", "完全削除", "永久删除", "영구 삭제")
    }

    pub fn edit_image_btn(self) -> &'static str {
        self.pick("Edit Image (Ctrl+E)", "画像編集 (Ctrl+E)", "编辑图片 (Ctrl+E)", "이미지 편집 (Ctrl+E)")
    }

    pub fn ocr_extract_btn(self) -> &'static str {
        self.pick("OCR Extract Text", "OCR 文字抽出", "OCR 提取文字", "OCR 텍스트 추출")
    }

    pub fn copy_ocr_btn(self) -> &'static str {
        self.pick("Copy OCR", "OCR コピー", "复制 OCR", "OCR 복사")
    }

    pub fn paste_ocr_btn(self) -> &'static str {
        self.pick("Paste OCR", "OCR 貼り付け", "粘贴 OCR", "OCR 붙여넣기")
    }

    pub fn inline_edit_title(self) -> &'static str {
        self.pick("Inline Edit", "インライン編集", "行内编辑", "인라인 편집")
    }

    pub fn paste_edited_btn(self) -> &'static str {
        self.pick("Paste once", "今回だけ貼り付け", "仅粘贴一次", "한 번만 붙여넣기")
    }

    pub fn save_only(self) -> &'static str {
        self.pick("Save only", "保存のみ", "仅保存", "저장만")
    }

    pub fn save_and_paste_btn(self) -> &'static str {
        self.pick("Save & Paste", "保存して貼り付け", "保存并粘贴", "저장 및 붙여넣기")
    }

    pub fn cancel_btn(self) -> &'static str {
        self.pick("Cancel", "キャンセル", "取消", "취소")
    }

    pub fn clipboard_error(self, error: kopipe_ipc::ClipboardWriteError) -> &'static str {
        match error {
            kopipe_ipc::ClipboardWriteError::Failed => self.pick(
                "Couldn't copy. Try again.",
                "コピーできませんでした。もう一度お試しください",
                "复制失败，请重试。",
                "복사하지 못했습니다. 다시 시도하세요.",
            ),
            kopipe_ipc::ClipboardWriteError::Unconfirmed => self.pick(
                "Copy unconfirmed. Check before retrying.",
                "コピーの結果が不明です。再試行の前にご確認ください",
                "无法确认复制结果，请先检查再重试。",
                "복사 여부를 알 수 없습니다. 다시 시도하기 전에 확인하세요.",
            ),
        }
    }

    pub fn copy_btn(self) -> &'static str {
        self.pick("Copy", "コピー", "复制", "복사")
    }

    pub fn copied_full_text(self) -> &'static str {
        self.pick("Copied full text", "全文をコピーしました", "已复制全文", "전체 텍스트를 복사했습니다")
    }

    pub fn paste_enter_btn(self) -> &'static str {
        self.pick("Paste (Enter)", "貼り付け (Enter)", "粘贴 (Enter)", "붙여넣기 (Enter)")
    }

    // Settings common labels & subtitles
    pub fn enabled_label(self) -> &'static str {
        self.pick("Enabled", "有効", "已开启", "켜짐")
    }

    pub fn off_label(self) -> &'static str {
        self.pick("Off", "オフ", "关闭", "꺼짐")
    }

    pub fn active_label(self) -> &'static str {
        self.pick("Active", "適用中", "当前使用", "적용 중")
    }

    pub fn settings_kbd_hint(self) -> &'static str {
        self.pick(
            "Tab / Ctrl+1–8 Sections · ↑↓ Item · ←→ Step · Space/Enter Toggle · / Search · Ctrl+S Save",
            "Tab / Ctrl+1–8 カテゴリ · ↑↓ 項目 · ←→ 変更 · Space/Enter 切替 · / 検索 · Ctrl+S 保存",
            "Tab / Ctrl+1–8 分区 · ↑↓ 选项 · ←→ 调整 · Space/Enter 切换 · / 搜索 · Ctrl+S 保存",
            "Tab / Ctrl+1–8 섹션 · ↑↓ 항목 · ←→ 변경 · Space/Enter 전환 · / 검색 · Ctrl+S 저장",
        )
    }

    pub fn toggle_key_title(self) -> &'static str {
        self.pick("Key to open the simple window", "シンプルな画面を開くキー", "打开简洁窗口的快捷键", "간단한 창을 여는 키")
    }

    pub fn toggle_details_key_title(self) -> &'static str {
        self.pick("Key to open the detailed window", "詳細画面を開くキー", "打开详细窗口的快捷键", "자세한 창을 여는 키")
    }

    pub fn shortcut_card_hint(self) -> &'static str {
        self.pick(
            "Works in every app. Press Enter, then the new keys. Save with Ctrl+S.",
            "どのアプリからでも使えます。Enter の後に新しいキーを押し、Ctrl+S で保存します。",
            "在任何应用中都可使用。按 Enter，再按新的快捷键，然后用 Ctrl+S 保存。",
            "모든 앱에서 사용할 수 있습니다. Enter를 누르고 새 키를 누른 뒤 Ctrl+S로 저장합니다.",
        )
    }

    pub fn shortcut_recording_hint(self) -> &'static str {
        self.pick(
            "Backspace turns the shortcut off. Esc keeps the current one.",
            "Backspace で割り当てなし、Esc で今のキーのまま戻ります。",
            "Backspace 取消分配，Esc 保留当前快捷键。",
            "Backspace는 할당 해제, Esc는 현재 키를 유지합니다.",
        )
    }

    pub fn shortcut_elsewhere(self) -> &'static str {
        self.pick(
            "Assign a key to this command in your desktop's settings.",
            "OS やデスクトップの設定で、このコマンドにキーを割り当ててください。",
            "请在系统或桌面设置中为此命令分配快捷键。",
            "운영체제나 데스크톱 설정에서 이 명령에 키를 할당하세요.",
        )
    }

    pub fn press_keys(self) -> &'static str {
        self.pick("Press the keys…", "キーを押してください…", "请按下快捷键…", "키를 누르세요…")
    }

    pub fn shortcut_rejected(self) -> &'static str {
        self.pick(
            "Hold Super, Ctrl or Alt with a letter, number or named key",
            "Super・Ctrl・Alt と、文字・数字などのキーを組み合わせてください",
            "请将 Super、Ctrl 或 Alt 与字母、数字等按键组合使用",
            "Super, Ctrl 또는 Alt를 문자, 숫자 등의 키와 함께 누르세요",
        )
    }

    pub fn settings_section_subtitle(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick(
                "Choose language, font size, UI window size, background translucency, and color theme.",
                "表示言語・文字サイズ・ウィンドウの大きさ・透過度・テーマをプレビューを見ながら設定します。",
                "实时预览并调整界面语言、字体大小、窗口尺寸、背景透明度与配色主题。",
                "언어, 글꼴 크기, 창 크기, 투명도 및 색상 테마를 실시간 미리보기로 설정합니다.",
            ),
            1 => self.pick(
                "Choose which tabs appear, their order, and the window layout.",
                "表示するタブと並び順、ポップアップの配置を設定します。",
                "选择显示的标签页、排序和弹窗布局。",
                "표시할 탭과 순서, 창 배치를 설정합니다.",
            ),
            2 => self.pick(
                "Turn individual kopipe capabilities on or off.",
                "ローマ字検索・自動貼り付け・シェル履歴などの機能ごとに有効/無効を切り替えます。",
                "按需开启或关闭拼音搜索、自动粘贴、终端历史等各项功能。",
                "로마자 검색, 자동 붙여넣기, 셸 기록 등 개별 기능을 켜거나 끕니다.",
            ),
            3 => self.pick(
                "Control how API keys, tokens, and password managers are handled.",
                "API キーやトークンの自動隔離や、パスワード管理アプリの扱いを設定します。",
                "控制 API 密钥、令牌自动隔离及密码管理器的处理策略。",
                "API 키, 토큰 자동 격리 및 비밀번호 관리자 처리 방식을 제어합니다.",
            ),
            4 => self.pick(
                "Configure how AI coding agents access your clipboard, local/Tailscale MCP, and secrets.",
                "AI コーディングエージェント（ローカル・Tailscale MCP / Hooks）の権限と自動記録を設定します。",
                "配置 AI 编程助手（本地/Tailscale MCP 与 Hooks）的访问权限和自动记录。",
                "AI 코딩 에이전트(로컬/Tailscale MCP 및 Hooks)의 권한과 자동 기록을 설정합니다.",
            ),
            5 => self.pick(
                "Adjust history retention limits and default Enter behavior.",
                "履歴の保存件数・保持期間・Enter キーの既定動作を調整します。",
                "调整历史记录保留上限、保存天数与 Enter 默认行为。",
                "기록 보관 한도, 보관 기간 및 기본 Enter 동작을 조정합니다.",
            ),
            6 => self.pick(
                "Configure offline-first multi-machine sync over Tailscale. Secrets are never synced.",
                "Tailscale 経由のオフライン対応マルチマシン同期を設定します。シークレットは同期されません。",
                "配置基于 Tailscale 的离线优先多机同步。密钥永不同步。",
                "Tailscale 기반 오프라인 우선 멀티머신 동기화를 설정합니다. 시크릿은 동기화되지 않습니다.",
            ),
            _ => self.keybindings_section_subtitle(),
        }
    }

    pub fn tab_description(self, id: &str) -> &'static str {
        match id {
            "all" => self.pick(
                "Recent clips. Search here to include notes from Later.",
                "コピーした履歴です。検索すると「後で貼る」も一緒に探せます。",
                "最近复制的内容。搜索时也会包含稍后粘贴。",
                "최근 복사 내역입니다. 검색하면 나중에 붙여넣기도 포함됩니다.",
            ),
            "later" => self.pick(
                "Write a note now and paste it whenever you need it.",
                "ここに文章を保存して、必要なときに貼り付けられます。",
                "先保存文字，需要时再粘贴。",
                "글을 저장해 두고 필요할 때 붙여넣으세요.",
            ),
            "pinned" => self.pick(
                "Favorite items that never expire",
                "自動削除されないお気に入り・ピン留め項目",
                "永不过期的置顶收藏项目",
                "만료되지 않는 고정 항목",
            ),
            "snippets" => self.pick(
                "Reusable templates with {{variables}}",
                "{{変数}} 付きの再利用テンプレート",
                "支持 {{变量}} 的可复用文本模板",
                "{{변수}}를 지원하는 재사용 스니펫",
            ),
            "prompts" => self.pick(
                "Captured AI agent prompts & responses",
                "自動収集した AI エージェントのプロンプトと応答",
                "自动捕获的 AI 助手提示词与回复",
                "자동 수집된 AI 에이전트 프롬프트 및 응답",
            ),
            "timeline" => self.pick(
                "Unified chronological timeline of clipboard and shell commands",
                "クリップボードとシェル履歴を時系列で統合表示",
                "按时间顺序聚合剪贴板与终端命令",
                "클립보드와 셸 명령을 시간순으로 통합 표시",
            ),
            "text" => self.pick(
                "Plain text and code snippets",
                "プレーンテキストおよびコード断片",
                "纯文本与代码片段",
                "일반 텍스트 및 코드 스니펫",
            ),
            "images" => self.pick(
                "Screenshots and copied images",
                "スクリーンショットやコピーした画像",
                "截图与复制的图片",
                "스크린샷 및 복사한 이미지",
            ),
            "links" => self.pick(
                "URLs and web links",
                "URL や Web リンク",
                "网址与网页链接",
                "URL 및 웹 링크",
            ),
            "files" => self.pick(
                "Recent files from Downloads, Desktop, and Pictures",
                "Downloads / Desktop / Pictures の最近更新されたファイル",
                "Downloads、Desktop 和 Pictures 中的最近文件",
                "Downloads, Desktop, Pictures의 최근 파일",
            ),
            "shell" => self.pick(
                "Recent commands from bash, zsh, and fish",
                "bash / zsh / fish の最近の実行コマンド",
                "来自 bash、zsh、fish 的最近终端命令",
                "bash, zsh, fish의 최근 명령어",
            ),
            "colors" => self.pick(
                "Sampled colors with HEX / RGB / HSL / OKLCH",
                "HEX / RGB / HSL / OKLCH 変換対応のカラー履歴",
                "支持 HEX / RGB / HSL / OKLCH 转换的颜色记录",
                "HEX / RGB / HSL / OKLCH 변환 지원 색상 기록",
            ),
            "secrets" => self.pick(
                "Isolated API keys and tokens (masked by default)",
                "通常履歴から分けた API キー・トークン（初期設定は伏せ字）",
                "隔离存储的 API 密钥与令牌（默认掩码）",
                "격리된 API 키 및 토큰 (기본 마스킹)",
            ),
            "trash" => self.pick(
                "Soft-deleted history items (excluded from normal search)",
                "削除した履歴（通常検索には出ず、復元できます）",
                "已软删除的历史记录（不参与常规搜索，可恢复）",
                "임시 삭제된 항목 (일반 검색 제외·복원 가능)",
            ),
            _ => "",
        }
    }

    pub fn release_alt_to_paste(self) -> &'static str {
        self.pick(
            "Release Alt to paste",
            "Alt を離して貼り付け",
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
            "表示言語を選びます（「自動」は OS の言語に合わせます）。",
            "选择界面显示语言（Auto 将自动跟随系统语言：英文 / 日文 / 中文 / 韩文）。",
            "UI 표시 언어를 선택합니다 (Auto는 OS 로캘을 자동으로 따릅니다).",
        )
    }

    pub fn font_size_title(self) -> &'static str {
        self.pick("Font Size", "フォントサイズ", "字体大小", "글꼴 크기")
    }

    pub fn font_size_desc(self) -> &'static str {
        self.pick(
            "Scale all UI text and icons from 12px to 22px (live preview updates immediately).",
            "画面全体の文字とアイコンの大きさを 12px〜22px で調整します（すぐ反映されます）。",
            "在 12px 至 22px 之间调整界面文字与图标大小（实时预览）。",
            "전체 UI 텍스트와 아이콘 크기를 12px~22px 범위에서 조절합니다 (실시간 미리보기).",
        )
    }

    pub fn window_size_title(self) -> &'static str {
        self.pick("UI Window Size", "ウィンドウの大きさ", "界面窗口大小", "UI 창 크기")
    }

    pub fn window_size_desc(self) -> &'static str {
        self.pick(
            "Size of the detailed window; it shrinks to fit smaller displays. The simple window follows the font size.",
            "詳細画面の大きさです（小さい画面では自動で収まります）。シンプルな画面の大きさは文字サイズで決まります。",
            "详细视图的窗口大小（在小屏幕上会自动适配）。简洁窗口的大小取决于字号。",
            "자세히 보기 창의 크기입니다(작은 화면에 자동 맞춤). 간단한 창의 크기는 글자 크기를 따릅니다.",
        )
    }

    pub fn width_label(self) -> &'static str {
        self.pick("Width", "幅", "宽度", "너비")
    }

    pub fn height_label(self) -> &'static str {
        self.pick("Height", "高さ", "高度", "높이")
    }

    pub fn settings_section_label(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick("Appearance", "外観・言語", "外观与语言", "외관 및 언어"),
            1 => self.pick("Tabs & Layout", "タブ・レイアウト", "标签与布局", "탭 및 레이아웃"),
            2 => self.pick("Features", "機能", "功能", "기능"),
            3 => self.pick("Privacy & Secrets", "プライバシー・機密", "隐私与密钥", "개인정보 및 시크릿"),
            4 => self.pick("Agent & MCP", "Agent・MCP", "Agent 与 MCP", "Agent 및 MCP"),
            5 => self.pick("History & Paste", "履歴・貼り付け", "历史与粘贴", "기록 및 붙여넣기"),
            6 => self.pick("Sync", "同期", "同步", "동기화"),
            _ => self.keybindings_section_label(),
        }
    }

    pub fn cmd_sync_now(self) -> &'static str {
        self.pick(
            "Sync now (Tailscale)",
            "今すぐ同期 (Tailscale)",
            "立即同步 (Tailscale)",
            "지금 동기화 (Tailscale)",
        )
    }

    pub fn help_title(self) -> &'static str {
        self.pick(
            "kopipe Keyboard Guide",
            "kopipe キーボードガイド",
            "kopipe 快捷键指南",
            "kopipe 단축키 가이드",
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

    pub fn new_text_label(self, tab: crate::CategoryTab) -> &'static str {
        if tab == crate::CategoryTab::Prompts {
            self.pick("New prompt", "プロンプトを追加", "新建提示词", "새 프롬프트")
        } else {
            self.pick("Write for later", "後で貼る文章を作成", "新建稍后粘贴内容", "나중에 붙여넣을 글 작성")
        }
    }

    pub fn save_record(self) -> &'static str {
        self.pick("Save  Ctrl+Enter", "保存  Ctrl+Enter", "保存  Ctrl+Enter", "저장  Ctrl+Enter")
    }

    pub fn cancel_esc(self) -> &'static str {
        self.pick("Cancel (Esc)", "キャンセル (Esc)", "取消 (Esc)", "취소 (Esc)")
    }

    pub fn save_file(self) -> &'static str {
        self.pick("Save File", "ファイル保存", "保存文件", "파일 저장")
    }

    pub fn transform_title(self, transform: kopipe_core::TextTransform) -> &'static str {
        use kopipe_core::TextTransform::*;
        match transform {
            StripUrlTracking => self.pick("Clean URL", "URL の追跡情報を削除", "清理网址跟踪参数", "URL 추적 정보 제거"),
            UrlEncode => self.pick("URL encode", "URL エンコード", "URL 编码", "URL 인코딩"),
            UrlDecode => self.pick("URL decode", "URL デコード", "URL 解码", "URL 디코딩"),
            JsonPretty => self.pick("Pretty JSON", "JSON を整形", "格式化 JSON", "JSON 보기 좋게 정렬"),
            JsonMinify => self.pick("Minify JSON", "JSON を圧縮", "压缩 JSON", "JSON 압축"),
            Base64Encode => self.pick("Base64 encode", "Base64 エンコード", "Base64 编码", "Base64 인코딩"),
            Base64Decode => self.pick("Base64 decode", "Base64 デコード", "Base64 解码", "Base64 디코딩"),
            SingleLine => self.pick("Single line", "1行にまとめる", "合并为单行", "한 줄로 합치기"),
            TrimDedent => self.pick("Trim and dedent", "行末の空白と共通の字下げを削除", "清除行尾空格和公共缩进", "끝 공백 및 공통 들여쓰기 제거"),
            QuoteLines => self.pick("Quote lines", "各行を引用", "逐行引用", "줄마다 인용"),
        }
    }

    pub fn copy_single_line(self) -> &'static str {
        self.pick("Join to 1 Line", "1行に結合", "合并为单行", "한 줄로 합치기")
    }

    pub fn tip_join_single_line(self) -> &'static str {
        self.pick(
            "Remove line breaks and copy all text as a single line",
            "改行や余分な空白をスペース1つに詰めて1行でコピー",
            "移除换行和多余空白，合并为一行并复制",
            "줄바꿈과 여분의 공백을 한 줄로 합쳐 복사",
        )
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
        self.pick("Read (Ctrl+R)", "閲覧モード (Ctrl+R)", "阅读视图 (Ctrl+R)", "읽기 모드 (Ctrl+R)")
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
            "閲覧モードで開く",
            "打开阅读模式（纯键盘阅读长文本）",
            "읽기 모드 열기 (키보드 전용 긴 텍스트)",
        )
    }

    pub fn cmd_paste_selected(self) -> &'static str {
        self.pick("Paste Selected Item", "選択項目を貼り付け", "粘贴所选项目", "선택 항목 붙여넣기")
    }

    pub fn rich_text_title(self) -> &'static str {
        self.pick("Keep Rich Text", "書式を保存", "保留富文本", "서식 있는 텍스트 보관")
    }

    pub fn rich_text_desc(self) -> &'static str {
        self.pick(
            "Save HTML alongside copied text for rich text or Markdown paste. Enter still pastes plain text.",
            "コピーしたテキストと一緒に HTML を保存し、書式付きや Markdown で貼り付けられます。Enter ではプレーンテキストを貼り付けます。",
            "复制文本时同时保存 HTML，可粘贴为富文本或 Markdown。按 Enter 仍粘贴纯文本。",
            "복사한 텍스트와 함께 HTML을 저장해 서식을 유지하거나 Markdown으로 붙여넣습니다. Enter로는 일반 텍스트를 붙여넣습니다.",
        )
    }

    pub fn paste_rich_btn(self) -> &'static str {
        self.pick("Paste Rich", "書式付きで貼り付け", "粘贴富文本", "서식 유지 붙여넣기")
    }

    pub fn paste_markdown_btn(self) -> &'static str {
        self.pick("Paste Markdown", "Markdown で貼り付け", "粘贴为 Markdown", "Markdown으로 붙여넣기")
    }

    pub fn cmd_select_row(self) -> &'static str {
        self.pick(
            "Select or deselect this row",
            "この行を選択に追加・解除",
            "选择或取消选择此行",
            "이 행 선택 또는 해제",
        )
    }

    pub fn cmd_copy_only(self) -> &'static str {
        self.pick("Copy Selected Item (No Paste)", "選択項目をコピーのみ", "仅复制所选项目", "선택 항목 복사만 하기")
    }

    pub fn cmd_edit_inline(self) -> &'static str {
        self.pick("Edit Selected Inline", "選択項目をインライン編集", "行内编辑所选项目", "선택 항목 인라인 편집")
    }

    pub fn cmd_external_editor(self) -> &'static str {
        self.pick("Open in External $EDITOR", "外部エディター ($EDITOR) で開く", "在外部编辑器中打开", "외부 편집기($EDITOR)로 열기")
    }

    pub fn cmd_save_file(self) -> &'static str {
        self.pick("Save Selected to File", "選択項目をファイル保存", "保存所选项目到文件", "선택 항목 파일로 저장")
    }

    pub fn cmd_toggle_pin(self) -> &'static str {
        self.pick("Toggle Pin", "ピン留めを切り替え", "切换置顶", "고정 전환")
    }

    pub fn cmd_delete_item(self) -> &'static str {
        self.pick("Move Selected to Bin", "選択項目をゴミ箱へ", "移至回收站", "선택 항목 휴지통으로 이동")
    }

    pub fn review_deletion(self) -> &'static str {
        self.pick("Review permanent deletion", "完全削除の確認画面を開く", "确认永久删除", "영구 삭제 확인 창 열기")
    }

    pub fn preview_link(self) -> &'static str {
        self.pick("Preview page", "リンク先を見る", "预览网页", "페이지 미리보기")
    }

    pub fn cmd_open_url(self) -> &'static str {
        self.pick("Open Selected URL in Browser", "選択 URL をブラウザで開く", "在浏览器中打开链接", "선택 URL 브라우저로 열기")
    }

    pub fn edit_snippet(self) -> &'static str {
        self.pick("Edit snippet", "スニペットを編集", "编辑片段", "스니펫 편집")
    }

    pub fn cmd_new_snippet(self) -> &'static str {
        self.pick("Add New Snippet Template", "スニペットを新規作成", "新建片段模板", "새 스니펫 템플릿 추가")
    }

    pub fn cmd_new_secret(self) -> &'static str {
        self.pick("Add New Secret to Vault", "シークレットを追加", "添加新密钥到保险库", "볼트에 새 시크릿 추가")
    }

    pub fn cmd_agent_bundle(self) -> &'static str {
        self.pick("Create a private bundle", "バンドルを作成", "创建私密上下文包", "비공개 번들 만들기")
    }

    pub fn saved_bundles(self) -> &'static str {
        self.pick("Saved bundles", "保存したバンドル", "已保存的上下文包", "저장된 번들")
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
        self.pick("Pause Recording (Incognito)", "記録を一時停止", "暂停记录（隐私模式）", "기록 일시 중지 (시크릿 모드)")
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

    pub fn cmd_font_larger(self) -> &'static str {
        self.pick("Font Size: Larger (+1px)", "フォントサイズ: 大きく (+1px)", "字体大小: 增大 (+1px)", "글꼴 크기: 크게 (+1px)")
    }

    pub fn cmd_font_smaller(self) -> &'static str {
        self.pick("Font Size: Smaller (-1px)", "フォントサイズ: 小さく (-1px)", "字体大小: 减小 (-1px)", "글꼴 크기: 작게 (-1px)")
    }

    pub fn cmd_font_reset(self) -> &'static str {
        self.pick("Font Size: Reset Default (16px)", "フォントサイズ: 標準に戻す (16px)", "字体大小: 恢复默认 (16px)", "글꼴 크기: 기본값 복원 (16px)")
    }

    pub fn cmd_window_size_prefix(self) -> &'static str {
        self.pick("UI Size", "UI サイズ", "窗口大小", "UI 크기")
    }
}
