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

    pub fn recording_status(self, status: super::DaemonStatus) -> &'static str {
        use super::DaemonStatus::*;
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

    pub fn search_placeholder(self) -> &'static str {
        self.pick(
            "Search history…",
            "履歴を検索…",
            "搜索历史…",
            "기록 검색…",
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

    pub fn tip_scope(self) -> &'static str {
        self.pick(
            "Toggle Scope: Global / Active App (Ctrl+F)",
            "検索範囲を切替: すべて / 現在のアプリ (Ctrl+F)",
            "切换搜索范围：全局 / 当前应用 (Ctrl+F)",
            "검색 범위 전환: 전체 / 현재 앱 (Ctrl+F)",
        )
    }

    pub fn tip_expand(self) -> &'static str {
        self.pick(
            "Toggle Expanded Preview (Ctrl+L)",
            "拡大プレビューを切替 (Ctrl+L)",
            "切换全屏预览 (Ctrl+L)",
            "확대 미리보기 전환 (Ctrl+L)",
        )
    }

    pub fn tip_compact(self) -> &'static str {
        self.pick(
            "Toggle Compact / 2-Pane Mode (Ctrl+/)",
            "コンパクト / 2ペイン表示を切替 (Ctrl+/)",
            "切换紧凑 / 双栏模式 (Ctrl+/)",
            "컴팩트 / 2분할 모드 전환 (Ctrl+/)",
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

    pub fn tip_palette(self) -> &'static str {
        self.pick(
            "Command Palette (Ctrl+Shift+P / Ctrl+Space)",
            "コマンドパレット (Ctrl+Shift+P / Ctrl+Space)",
            "命令面板 (Ctrl+Shift+P / Ctrl+Space)",
            "명령 팔레트 (Ctrl+Shift+P / Ctrl+Space)",
        )
    }

    pub fn tip_help(self) -> &'static str {
        self.pick(
            "Keyboard Guide (Hold Ctrl 500ms)",
            "キーボードガイド (Ctrl 長押し 500ms)",
            "快捷键指南 (长按 Ctrl 500ms)",
            "단축키 가이드 (Ctrl 길게 누르기 500ms)",
        )
    }

    pub fn tip_settings(self) -> &'static str {
        self.pick("Settings (Ctrl+,)", "設定を開く (Ctrl+,)", "打开设置 (Ctrl+,)", "설정 열기 (Ctrl+,)")
    }

    pub fn tip_daemon_status(self) -> &'static str {
        self.pick(
            "Click to toggle Incognito pause/resume",
            "クリックで一時停止（インコグニート）/ 再開を切替",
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
            "Loading Secrets Vault...",
            "シークレットを読み込み中...",
            "正在加载密钥保险库...",
            "시크릿 볼트 불러오는 중...",
        )
    }

    pub fn empty_snippets(self) -> &'static str {
        self.pick(
            "No snippets yet. Press Ctrl+A to create one.",
            "スニペットがありません。Ctrl+A で新規作成できます。",
            "暂无片段。按 Ctrl+A 新建一个。",
            "스니펫이 없습니다. Ctrl+A로 새로 만드세요.",
        )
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
            "No secrets. Detected keys can be saved here in plain text. Previews are masked.",
            "シークレットはありません。検出した鍵は平文で保存され、一覧には伏せ字で表示されます。",
            "暂无密钥。检测到的密钥可在此以明文保存，预览会隐藏密钥值。",
            "시크릿이 없습니다. 감지된 키는 평문으로 저장되며 미리보기에서는 가려집니다.",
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
    pub fn open_url_btn(self) -> &'static str {
        self.pick("Open URL", "URL を開く", "打开链接", "URL 열기")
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
        self.pick("Paste OCR", "OCR 貼付", "粘贴 OCR", "OCR 붙여넣기")
    }

    pub fn inline_edit_title(self) -> &'static str {
        self.pick("Inline Edit", "インライン編集", "行内编辑", "인라인 편집")
    }

    pub fn paste_edited_btn(self) -> &'static str {
        self.pick("Paste Edited", "編集結果を貼付", "粘贴修改内容", "수정본 붙여넣기")
    }

    pub fn save_and_paste_btn(self) -> &'static str {
        self.pick("Save & Paste", "保存して貼付", "保存并粘贴", "저장 및 붙여넣기")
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

    pub fn paste_enter_btn(self) -> &'static str {
        self.pick("Paste (Enter)", "貼付 (Enter)", "粘贴 (Enter)", "붙여넣기 (Enter)")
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
            "Tab / 1–6 Sections · ↑/↓ Item · Enter/Space Toggle · Ctrl+S Save",
            "Tab / 1–6 カテゴリ · ↑/↓ 項目 · Enter/Space 切替 · Ctrl+S 保存",
            "Tab / 1–6 分区 · ↑/↓ 选项 · Enter/Space 切换 · Ctrl+S 保存",
            "Tab / 1–6 섹션 · ↑/↓ 항목 · Enter/Space 전환 · Ctrl+S 저장",
        )
    }

    pub fn settings_section_subtitle(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick(
                "Choose language, font size, UI window size, background translucency, and color theme.",
                "表示言語・フォントサイズ・ウィンドウの大きさ・透過度・カラーテーマをライブプレビュー付きで設定します。",
                "实时预览并调整界面语言、字体大小、窗口尺寸、背景透明度与配色主题。",
                "언어, 글꼴 크기, 창 크기, 투명도 및 색상 테마를 실시간 미리보기로 설정합니다.",
            ),
            1 => self.pick(
                "Choose which tabs appear, their order, and window layout.",
                "表示するタブのオン/オフ、並び順、ポップアップ配置を設定します。",
                "选择显示的标签页、排序以及弹窗位置与布局。",
                "표시할 탭, 순서 및 창 배치 레이아웃을 설정합니다.",
            ),
            2 => self.pick(
                "Turn individual kopipe capabilities on or off.",
                "ローマ字検索・自動ペースト・シェル履歴などの機能ごとに有効/無効を切り替えます。",
                "按需开启或关闭拼音搜索、自动粘贴、终端历史等各项功能。",
                "로마자 검색, 자동 붙여넣기, 셸 기록 등 개별 기능을 켜거나 끕니다.",
            ),
            3 => self.pick(
                "Control how API keys, tokens, and password managers are handled.",
                "API キーやトークンの自動隔離、パスワードマネージャの扱いを制御します。",
                "控制 API 密钥、令牌自动隔离及密码管理器的处理策略。",
                "API 키, 토큰 자동 격리 및 비밀번호 관리자 처리 방식을 제어합니다.",
            ),
            4 => self.pick(
                "Configure how AI coding agents access your clipboard and secrets.",
                "AI コーディングエージェント（MCP / Hooks）のアクセス権限と自動記録を設定します。",
                "配置 AI 编程助手（MCP / Hooks）访问剪贴板与密钥的权限。",
                "AI 코딩 에이전트(MCP / Hooks)의 클립보드 및 시크릿 접근을 설정합니다.",
            ),
            _ => self.pick(
                "Adjust history retention limits and default Enter behavior.",
                "履歴の保存件数・保持期間・Enter キーの既定動作を調整します。",
                "调整历史记录保留上限、保存天数与 Enter 默认行为。",
                "기록 보관 한도, 보관 기간 및 기본 Enter 동작을 조정합니다.",
            ),
        }
    }

    pub fn tab_description(self, id: &str) -> &'static str {
        match id {
            "all" => self.pick(
                "Unified timeline of all non-secret clipboard items",
                "シークレット以外の全クリップボード履歴一覧",
                "所有非密钥剪贴板记录汇总",
                "시크릿을 제외한 모든 클립보드 기록",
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
                "通常履歴から隔離された API キー・トークン（既定マスク）",
                "隔离存储的 API 密钥与令牌（默认掩码）",
                "격리된 API 키 및 토큰 (기본 마스킹)",
            ),
            "trash" => self.pick(
                "Soft-deleted history items (excluded from normal search)",
                "一時削除された履歴（通常検索から除外・復元可能）",
                "已软删除的历史记录（不参与常规搜索，可恢复）",
                "임시 삭제된 항목 (일반 검색 제외·복원 가능)",
            ),
            _ => "",
        }
    }

    pub fn help_nav_desc(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick("Move selection", "選択を移動", "移动选中项", "선택 이동"),
            1 => self.pick("Multi-select items", "複数選択", "多选项目", "다중 선택"),
            2 => self.pick("Paste / Copy only", "貼付 / コピーのみ", "粘贴 / 仅复制", "붙여넣기 / 복사만"),
            3 => self.pick("Quick paste Nth item", "N番目を即ペースト", "快速粘贴第 N 项", "N번째 빠른 붙여넣기"),
            4 => self.pick("One-hand cycle & paste", "片手巡回＆離して貼付", "单手循环并松手粘贴", "한 손 순환 및 붙여넣기"),
            _ => self.pick("Back / Close overlay", "戻る / 閉じる", "返回 / 关闭弹窗", "뒤로 / 닫기"),
        }
    }

    pub fn help_search_desc(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick("Next / Previous tab", "次 / 前のタブ", "下一个 / 上一个标签", "다음 / 이전 탭"),
            1 => self.pick("Tabs 1–9 (5 = Timeline)", "タブ 1–9 (5 = Timeline)", "标签 1–9 (5 = 时间线)", "탭 1–9 (5 = 타임라인)"),
            2 => self.pick("Shell / Colors / Secrets", "シェル / カラー / 機密", "终端 / 颜色 / 密钥", "셸 / 색상 / 시크릿"),
            3 => self.pick("Scope: Global / App", "検索範囲: 全体 / アプリ", "范围：全局 / 应用", "범위: 전체 / 앱"),
            4 => self.pick("Romaji/Pinyin + reverse IME-on", "ローマ字・逆変換検索", "拼音 / 反向输入法搜索", "로마자·역변환 검색"),
            _ => self.pick("Structured filters", "構造化フィルタ検索", "结构化筛选条件", "구조화 필터 검색"),
        }
    }

    pub fn help_agent_desc(self, idx: usize) -> &'static str {
        match idx {
            0 => self.pick("New / Saved bundles", "バンドル作成 / 保存済み", "新建 / 已保存的上下文包", "번들 만들기 / 저장된 번들"),
            1 => self.pick("Reader View / Command Palette", "長文閲覧 / コマンドパレット", "阅读模式 / 命令面板", "읽기 모드 / 명령 팔레트"),
            2 => self.pick("Add Record / Inline Edit", "新規追加 / インライン編集", "新增记录 / 行内编辑", "기록 추가 / 인라인 편집"),
            3 => self.pick("Screen OCR / Color picker", "画面 OCR / カラーピッカー", "屏幕 OCR / 取色器", "화면 OCR / 색상 추출"),
            _ => self.pick("Compact · Expand · Settings", "コンパクト · 拡大 · 設定", "紧凑 · 放大 · 设置", "컴팩트 · 확대 · 설정"),
        }
    }

    pub fn help_ctx_title(self, key: &str) -> &'static str {
        match key {
            "palette" => self.pick("Current Mode: Command Palette", "現在のモード: コマンドパレット", "当前模式：命令面板", "현재 모드: 명령 팔레트"),
            "reader" => self.pick("Current Mode: Reader View", "現在のモード: 長文閲覧モード", "当前模式：阅读模式", "현재 모드: 읽기 모드"),
            "settings" => self.pick("Current Mode: Settings", "現在のモード: 設定", "当前模式：设置", "현재 모드: 설정"),
            "text_edit" => self.pick("Current Mode: Inline Text Editor", "現在のモード: インラインテキスト編集", "当前模式：行内文本编辑", "현재 모드: 인라인 텍스트 편집"),
            "img_edit" => self.pick("Current Mode: Inline Image Editor", "現在のモード: インライン画像編集", "当前模式：行内图片编辑", "현재 모드: 인라인 이미지 편집"),
            "new_hist" => self.pick("Current Mode: Add History Record", "現在のモード: 履歴レコードを追加", "当前模式：添加历史记录", "현재 모드: 새 기록 추가"),
            "new_snip" => self.pick("Current Mode: New Snippet Template", "現在のモード: スニペット新規作成", "当前模式：新建片段模板", "현재 모드: 새 스니펫 작성"),
            "new_sec" => self.pick("Current Mode: Add Secret to Vault", "現在のモード: シークレットを Vault に追加", "当前模式：添加密钥到保险库", "현재 모드: 볼트에 시크릿 추가"),
            "snip_var" => self.pick("Current Mode: Fill Snippet Variables", "現在のモード: スニペット変数を入力", "当前模式：填写片段变量", "현재 모드: 스니펫 변수 입력"),
            "trash" => self.pick("Current Tab: Trash", "現在のタブ: ゴミ箱", "当前标签：回收站", "현재 탭: 휴지통"),
            "secrets" => self.pick("Current Tab: Secrets Vault", "現在のタブ: シークレット Vault", "当前标签：密钥保险库", "현재 탭: 시크릿 볼트"),
            "prompts" => self.pick("Current Tab: AI Agent Prompts", "現在のタブ: AI プロンプト", "当前标签：AI 提示词", "현재 탭: AI 프롬프트"),
            "timeline" => self.pick("Current Tab: Unified Timeline", "現在のタブ: 統合タイムライン", "当前标签：统一时间线", "현재 탭: 통합 타임라인"),
            "snippets" => self.pick("Current Tab: Reusable Snippets", "現在のタブ: スニペット", "当前标签：可复用片段", "현재 탭: 스니펫"),
            "images" => self.pick("Current Tab: Images & Screenshots", "現在のタブ: 画像・スクリーンショット", "当前标签：图片与截图", "현재 탭: 이미지 및 스크린샷"),
            _ => self.pick("Current Tab: Clipboard History", "現在のタブ: クリップボード履歴", "当前标签：剪贴板历史", "현재 탭: 클립보드 기록"),
        }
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

    pub fn font_size_title(self) -> &'static str {
        self.pick("Font Size", "フォントサイズ", "字体大小", "글꼴 크기")
    }

    pub fn font_size_desc(self) -> &'static str {
        self.pick(
            "Scale all UI text and icons from 12px to 22px (live preview updates immediately).",
            "UI 全体の文字とアイコンの大きさを 12px〜22px で調整します（ライブ反映）。",
            "在 12px 至 22px 之间调整界面文字与图标大小（实时预览）。",
            "전체 UI 텍스트와 아이콘 크기를 12px~22px 범위에서 조절합니다 (실시간 미리보기).",
        )
    }

    pub fn window_size_title(self) -> &'static str {
        self.pick("UI Window Size", "UI ウィンドウの大きさ", "界面窗口大小", "UI 창 크기")
    }

    pub fn window_size_desc(self) -> &'static str {
        self.pick(
            "Choose a size preset or fine-tune width and height (automatically fits smaller displays).",
            "プリセットまたは幅・高さの微調整でポップアップの大きさを設定します（画面サイズに自動収容）。",
            "选择预设或微调弹窗宽高（在小屏幕上会自动适配）。",
            "프리셋을 선택하거나 너비·높이를 미세 조정합니다 (작은 화면에 자동 맞춤).",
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
            "Add to history",
            "履歴に追加",
            "添加到历史记录",
            "기록에 추가",
        )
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

    pub fn review_deletion(self) -> &'static str {
        self.pick("Review permanent deletion", "完全削除の確認画面を開く", "确认永久删除", "영구 삭제 확인 창 열기")
    }

    pub fn confirm_cancel_deletion(self) -> &'static str {
        self.pick("Confirm / cancel deletion", "削除を確定 / キャンセル", "确认 / 取消删除", "삭제 확인 / 취소")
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
