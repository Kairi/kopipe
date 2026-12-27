use crate::{KopipeWindow, backend, chrome, hex_alpha, highlight, icons, search_text};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{
    ALL_TAB_IDS, DefaultPasteAction, KopipeConfig, KopipeMatcher, PasswordManagerPolicy,
    PasteStrategy, SecretAccessPolicy, SyncRole, THEME_PRESETS, ThemePalette, UiConfig,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    Appearance,
    TabsAndLayout,
    Features,
    PrivacyAndSecrets,
    AgentAndMcp,
    HistoryAndPaste,
    Sync,
}

impl SettingsSection {
    pub const ALL: [Self; 7] = [
        Self::Appearance,
        Self::TabsAndLayout,
        Self::Features,
        Self::PrivacyAndSecrets,
        Self::AgentAndMcp,
        Self::HistoryAndPaste,
        Self::Sync,
    ];
}

fn cycle_step<T: Copy + PartialEq>(current: T, choices: &[T], delta: isize) -> T {
    let len = choices.len();
    let idx = choices.iter().position(|&v| v == current).unwrap_or(0);
    let next = if delta >= 0 {
        (idx + delta as usize) % len
    } else {
        let step = (-delta) as usize % len;
        (idx + len - step) % len
    };
    choices[next]
}

fn step_index(idx: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    if delta >= 0 {
        (idx + delta as usize) % len
    } else {
        let step = (-delta) as usize % len;
        (idx + len - step) % len
    }
}

enum SettingValue {
    Toggle(bool),
    Choice(String),
    Segmented {
        options: Vec<(&'static str, bool)>,
        on_pick: fn(&mut KopipeWindow, usize),
    },
}

pub(crate) struct SettingsSearchEntry {
    pub(crate) section: SettingsSection,
    pub(crate) item_idx: usize,
    pub(crate) title: &'static str,
    pub(crate) description: &'static str,
    keywords: &'static str,
}

const APPEAR_LANGUAGE: usize = 0;
const APPEAR_FONT_SIZE: usize = 1;
const APPEAR_WINDOW_SIZE: usize = 2;
const APPEAR_OPACITY: usize = 3;
const APPEAR_THEME: usize = 4;

impl KopipeWindow {
    fn settings_tab_lists(&self) -> (Vec<String>, Vec<String>) {
        let mut enabled: Vec<String> = self
            .settings_draft
            .ui
            .tabs
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| ALL_TAB_IDS.contains(&s.as_str()))
            .collect();
        if enabled.is_empty() {
            enabled.push("all".to_string());
        }
        let disabled: Vec<String> = ALL_TAB_IDS
            .iter()
            .filter(|id| !enabled.iter().any(|e| e == **id))
            .map(|s| (*s).to_string())
            .collect();
        (enabled, disabled)
    }

    fn settings_search_catalog(&self) -> Vec<SettingsSearchEntry> {
        let t = self.l10n();
        vec![
            SettingsSearchEntry {
                section: SettingsSection::Appearance,
                item_idx: APPEAR_LANGUAGE,
                title: t.language_title(),
                description: t.language_desc(),
                keywords: "language locale english japanese chinese korean 言語 語言 언어",
            },
            SettingsSearchEntry {
                section: SettingsSection::Appearance,
                item_idx: APPEAR_FONT_SIZE,
                title: t.font_size_title(),
                description: t.font_size_desc(),
                keywords: "font size text px scale 文字サイズ フォント 字体 글꼴",
            },
            SettingsSearchEntry {
                section: SettingsSection::Appearance,
                item_idx: APPEAR_WINDOW_SIZE,
                title: t.window_size_title(),
                description: t.window_size_desc(),
                keywords: "window size width height popup ウィンドウ サイズ 窗口 크기",
            },
            SettingsSearchEntry {
                section: SettingsSection::Appearance,
                item_idx: APPEAR_OPACITY,
                title: t.pick("Window Translucency", "ウィンドウの透過度", "窗口透明度", "창 투명도"),
                description: t.pick(
                    "Background opacity and blur",
                    "背景の透過度とぼかし",
                    "背景不透明度与模糊",
                    "배경 투명도 및 블러",
                ),
                keywords: "opacity translucency blur glass alpha transparent 透過 半透明 透明 투명",
            },
            SettingsSearchEntry {
                section: SettingsSection::Appearance,
                item_idx: APPEAR_THEME,
                title: t.pick("Color Theme", "カラーテーマ", "配色主题", "색상 테마"),
                description: t.pick(
                    "Theme preset and light/dark palette",
                    "カラーテーマとライト／ダーク配色",
                    "主题预设与明暗配色",
                    "테마 프리셋 및 라이트/다크 색상",
                ),
                keywords: "theme color palette dark light tokyo catppuccin gruvbox nord rose pine テーマ 配色 테마",
            },
            SettingsSearchEntry {
                section: SettingsSection::TabsAndLayout,
                item_idx: 0,
                title: t.pick("Popup position", "表示位置", "弹窗位置", "팝업 위치"),
                description: t.pick(
                    "Caret, mouse, or screen center",
                    "カーソル位置・マウス位置・中央",
                    "光标、鼠标或居中",
                    "커서, 마우스 또는 중앙",
                ),
                keywords: "position caret cursor mouse center popup 位置 カーソル 居中 위치",
            },
            SettingsSearchEntry {
                section: SettingsSection::TabsAndLayout,
                item_idx: 1,
                title: t.pick("Compact Mode (Single-Pane List)", "コンパクト表示（1ペイン一覧）", "紧凑模式（单栏列表）", "컴팩트 모드 (단일 목록)"),
                description: t.pick(
                    "Hide right preview pane by default",
                    "右側のプレビュー欄を既定で隠す",
                    "默认隐藏右侧预览栏",
                    "오른쪽 미리보기 기본 숨김",
                ),
                keywords: "compact single pane preview hide コンパクト 1ペイン 紧凑 컴팩트",
            },
            SettingsSearchEntry {
                section: SettingsSection::TabsAndLayout,
                item_idx: 2,
                title: t.pick("Show pinned clips first", "ピン留めを先頭に表示", "置顶内容优先显示", "고정 항목 먼저 표시"),
                description: t.pick(
                    "Put pinned items above recent clips",
                    "未検索時にピン留めを先頭に表示",
                    "未搜索时优先显示置顶内容",
                    "검색 전 고정 항목 먼저 표시",
                ),
                keywords: "pin pinned sort order top ピン 置顶 고정",
            },
            SettingsSearchEntry {
                section: SettingsSection::TabsAndLayout,
                item_idx: 3,
                title: t.pick("Visible tabs & order", "表示するタブと並び順", "可见标签页与顺序", "표시할 탭 및 순서"),
                description: t.pick(
                    "Show, hide, and reorder category tabs",
                    "カテゴリタブの表示切替と並べ替え",
                    "显示、隐藏并排序分类标签页",
                    "카테고리 탭 표시, 숨기기 및 순서 변경",
                ),
                keywords: "tabs visible hide reorder category history snippets files shell secrets タブ 标签 탭",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 0,
                title: t.pick("CJK Romanized Search (JP / ZH / KO)", "日本語・中国語・韓国語の読み・ローマ字検索", "中日韩拼音与罗马字搜索 (JP / ZH / KO)", "한중일 로마자·발음 검색 (JP / ZH / KO)"),
                description: t.pick(
                    "Romaji, Yomigana, Pinyin, Zhuyin, and Hangul keys",
                    "ローマ字・読み・ピンイン・注音・ハングルキー検索",
                    "罗马字、假名读音、拼音、注音和韩语键位",
                    "로마자, 읽기, 병음, 주음 및 두벌식 검색",
                ),
                keywords: "romaji kanji kana pinyin zhuyin hangul cjk search ローマ字 読み 拼音 로마자",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 1,
                title: t.pick("Smart Auto-Paste", "自動貼り付け", "智能自动粘贴", "스마트 자동 붙여넣기"),
                description: t.pick(
                    "Paste automatically into the previous window",
                    "直前のウィンドウへ自動で貼り付け",
                    "自动粘贴到之前所在的窗口",
                    "이전 창에 자동으로 붙여넣기",
                ),
                keywords: "auto paste terminal gui clipboard 自動貼り付け 粘贴 붙여넣기",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 2,
                title: t.pick("Shell History Integration", "シェル履歴の連携", "终端历史记录集成", "셸 기록 연동"),
                description: t.pick(
                    "Index commands from bash, zsh, and fish",
                    "bash / zsh / fish のコマンド履歴を読み込む",
                    "索引 bash、zsh 和 fish 历史命令",
                    "bash, zsh, fish 명령어 기록 불러오기",
                ),
                keywords: "shell history bash zsh fish command terminal シェル 终端 셸",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 3,
                title: t.pick("Recent Files Browser", "最近のファイル一覧", "最近文件浏览", "최근 파일 탐색"),
                description: t.pick(
                    "Show recent files from Downloads, Desktop, Pictures",
                    "Downloads・Desktop・Pictures の最近のファイル",
                    "显示最近修改的文件",
                    "최근 수정된 파일 표시",
                ),
                keywords: "files recent downloads desktop pictures ファイル 文件 파일",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 4,
                title: t.pick("Screen Color Picker", "画面カラーピッカー", "屏幕取色器", "화면 색상 추출기"),
                description: t.pick(
                    "Sample colors and convert HEX / RGB / HSL / OKLCH",
                    "画面の色を取得し HEX / RGB / HSL / OKLCH に変換",
                    "拾取屏幕颜色并转换格式",
                    "화면 색상 추출 및 형식 변환",
                ),
                keywords: "color picker hex rgb hsl oklch screen カラー 色 取色 색상",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 5,
                title: t.pick("Inline Image Editor", "アプリ内画像エディター", "内置图片编辑器", "내장 이미지 편집기"),
                description: t.pick(
                    "Crop, highlight, mosaic, arrow, text, and resize",
                    "切り抜き・ハイライト・モザイク・矢印・文字・サイズ変更",
                    "裁剪、高亮、打码、箭头、标注与缩放",
                    "자르기, 강조, 모자이크, 화살표, 텍스트, 크기 조절",
                ),
                keywords: "image editor crop mosaic highlight arrow text resize 画像 图片 이미지",
            },
            SettingsSearchEntry {
                section: SettingsSection::Features,
                item_idx: 6,
                title: t.pick("Look Up Copied Links", "リンク先の情報を自動で取得", "自动获取链接信息", "링크 정보 자동으로 가져오기"),
                description: t.pick(
                    "Fetch title, description, and preview for copied URLs",
                    "コピーしたリンクのタイトル・説明・画像を取得",
                    "获取所复制链接的标题、说明和图片",
                    "복사한 링크의 제목, 설명, 이미지 가져오기",
                ),
                keywords: "link url prefetch preview ogp card リンク 链接 링크",
            },
            SettingsSearchEntry {
                section: SettingsSection::PrivacyAndSecrets,
                item_idx: 0,
                title: t.pick("Auto-Quarantine Secrets (API Keys & Tokens)", "API キー・トークンの自動隔離", "自动隔离密钥（API 密钥与令牌）", "시크릿 자동 격리 (API 키 및 토큰)"),
                description: t.pick(
                    "Isolate API keys, tokens, and private keys in Vault",
                    "API キー・トークン・秘密鍵をシークレットへ隔離",
                    "检测密钥并隔离到密钥标签页",
                    "API 키, 토큰, 개인 키를 시크릿 탭에 격리",
                ),
                keywords: "secret quarantine api key token jwt pem vault privacy 機密 シークレット 密钥 시크릿",
            },
            SettingsSearchEntry {
                section: SettingsSection::PrivacyAndSecrets,
                item_idx: 1,
                title: t.pick("Password Manager Copies", "パスワード管理アプリからのコピー", "密码管理器复制内容", "비밀번호 관리자 복사 항목"),
                description: t.pick(
                    "Skip or quarantine copies from 1Password, Bitwarden, KeePassXC",
                    "1Password・Bitwarden・KeePassXC のコピーをスキップまたは隔離",
                    "跳过或隔离来自密码管理器的复制内容",
                    "비밀번호 관리자 복사 항목 건너뛰기 또는 격리",
                ),
                keywords: "password manager 1password bitwarden keepass skip quarantine パスワード 密码 비밀번호",
            },
            SettingsSearchEntry {
                section: SettingsSection::PrivacyAndSecrets,
                item_idx: 2,
                title: t.pick("Secret Auto-Expiration TTL", "シークレットの有効期限", "密钥自动过期时间", "시크릿 자동 만료 시간"),
                description: t.pick(
                    "Expire unpinned secrets automatically",
                    "ピン留めしていないシークレットの自動削除期限",
                    "未置顶密钥的自动过期时长",
                    "미고정 시크릿 자동 만료 시간",
                ),
                keywords: "ttl expire secret hours retention 期限 过期 만료",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 0,
                title: t.pick("Agent Secret Access Permission", "エージェントのシークレット利用許可", "AI 助手密钥访问权限", "에이전트 시크릿 접근 권한"),
                description: t.pick(
                    "Ask, allow session, or deny agent secret requests",
                    "AI エージェントのシークレット要求時の確認方式",
                    "AI 助手请求密钥时的审批策略",
                    "AI 에이전트 시크릿 요청 승인 정책",
                ),
                keywords: "agent mcp secret permission ask allow deny approval エージェント 权限 에이전트",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 1,
                title: t.pick("MCP Default Read-Only Mode", "MCP の既定を読み取り専用にする", "MCP 默认只读模式", "MCP 기본 읽기 전용 모드"),
                description: t.pick(
                    "Disable MCP write tools by default",
                    "kopipe mcp 実行時に書き込みツールを無効化",
                    "运行 kopipe mcp 时禁用写入工具",
                    "kopipe mcp 실행 시 쓰기 도구 비활성화",
                ),
                keywords: "mcp read only write tools agent 読み取り専用 只读 읽기 전용",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 2,
                title: t.pick("Auto-Capture Agent Prompts & Responses", "エージェントのプロンプトと応答を自動記録", "自动记录 AI 助手提示词与回复", "에이전트 프롬프트 및 응답 자동 기록"),
                description: t.pick(
                    "Record prompts and replies via kopipe hook",
                    "kopipe hook 経由でプロンプトと応答を自動記録",
                    "通过 kopipe hook 记录提示词和回复",
                    "kopipe hook으로 프롬프트와 응답 기록",
                ),
                keywords: "agent capture hook prompt response claude codex プロンプト 提示词 프롬프트",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 3,
                title: t.pick("Auto-Copy Agent Responses to Clipboard", "エージェントの応答をクリップボードへ自動コピー", "自动将 AI 助手回复复制到剪贴板", "에이전트 응답을 클립보드에 자동 복사"),
                description: t.pick(
                    "Copy latest AI reply straight to clipboard",
                    "エージェントの最新応答をクリップボードへ自動コピー",
                    "自动将最新回复复制到剪贴板",
                    "최신 에이전트 응답을 클립보드에 자동 복사",
                ),
                keywords: "agent response copy clipboard 応答 回复 응답",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 4,
                title: t.pick("Auto-Copy Prompts to Clipboard", "プロンプトをクリップボードへ自動コピー", "自动将提示词复制到剪贴板", "프롬프트를 클립보드에 자동 복사"),
                description: t.pick(
                    "Also copy submitted prompts to clipboard",
                    "送信したプロンプトもクリップボードへコピー",
                    "也将提交的提示词复制到剪贴板",
                    "입력한 프롬프트도 클립보드에 복사",
                ),
                keywords: "prompt copy clipboard プロンプト 提示词 프롬프트",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 5,
                title: t.pick(
                    "Tailscale HTTP MCP Server",
                    "Tailscale HTTP MCP サーバー",
                    "Tailscale HTTP MCP 服务器",
                    "Tailscale HTTP MCP 서버",
                ),
                description: t.pick(
                    "Expose remote Streamable HTTP MCP over Tailscale (secrets always disabled)",
                    "Tailscale 経由でリモート HTTP MCP を公開（シークレットは常に無効）",
                    "通过 Tailscale 暴露远程 Streamable HTTP MCP（始终禁用密钥）",
                    "Tailscale로 원격 Streamable HTTP MCP 공개(시크릿은 항상 비활성화)",
                ),
                keywords: "tailscale http mcp remote server streamable サーバー 远程 원격",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 6,
                title: t.pick(
                    "Tailscale MCP Read-Only Mode",
                    "Tailscale MCP を読み取り専用にする",
                    "Tailscale MCP 只读模式",
                    "Tailscale MCP 읽기 전용 모드",
                ),
                description: t.pick(
                    "Disable write tools for remote Tailscale MCP clients",
                    "リモートの Tailscale MCP クライアントからの書き込みツールを無効化",
                    "对远程 Tailscale MCP 客户端禁用写入工具",
                    "원격 Tailscale MCP 클라이언트의 쓰기 도구 비활성화",
                ),
                keywords: "tailscale mcp read only remote 読み取り専用 只读 읽기 전용",
            },
            SettingsSearchEntry {
                section: SettingsSection::AgentAndMcp,
                item_idx: 7,
                title: t.pick(
                    "Tailscale MCP Bundle-Only Mode",
                    "Tailscale MCP を共有バンドル専用にする",
                    "Tailscale MCP 仅限共享包模式",
                    "Tailscale MCP 공유 번들 전용 모드",
                ),
                description: t.pick(
                    "Expose only clipboard_get_bundle over Tailscale HTTP MCP",
                    "Tailscale HTTP MCP で共有バンドルの取得ツールのみを公開",
                    "在 Tailscale HTTP MCP 中仅开放 clipboard_get_bundle",
                    "Tailscale HTTP MCP에서 clipboard_get_bundle만 공개",
                ),
                keywords: "tailscale mcp bundle only shared remote バンドル 共享包 번들",
            },
            SettingsSearchEntry {
                section: SettingsSection::HistoryAndPaste,
                item_idx: 0,
                title: t.pick("Default Enter Key Action", "Enter キーの既定動作", "Enter 键默认行为", "Enter 키 기본 동작"),
                description: t.pick(
                    "Paste immediately or copy to clipboard only",
                    "直前のアプリに貼り付けるかコピーのみにするか",
                    "立即粘贴或仅复制到剪贴板",
                    "바로 붙여넣기 또는 복사만 하기",
                ),
                keywords: "enter default paste copy clipboard action 貼り付け 粘贴 붙여넣기",
            },
            SettingsSearchEntry {
                section: SettingsSection::HistoryAndPaste,
                item_idx: 1,
                title: t.pick("Maximum History Items", "履歴の最大保存件数", "最大历史记录数", "최대 기록 수"),
                description: t.pick(
                    "Limit total unpinned clips before moving to Bin",
                    "上限を超えた未ピン留め履歴をゴミ箱へ移す",
                    "超出上限的未置顶记录移至回收站",
                    "한도를 넘은 미고정 기록 휴지통 이동",
                ),
                keywords: "history max items limit count 履歴 件数 历史 최대",
            },
            SettingsSearchEntry {
                section: SettingsSection::HistoryAndPaste,
                item_idx: 2,
                title: t.pick("History Retention Period", "履歴の保持期間", "历史保留期限", "기록 보관 기간"),
                description: t.pick(
                    "Days before inactive unpinned clips move to Bin",
                    "使わなかった未ピン留め履歴をゴミ箱へ移す日数",
                    "未置顶记录在指定天数后移至回收站",
                    "미고정 기록 보관 일수",
                ),
                keywords: "history retention days expire bin 保持期間 保留 보관",
            },
            SettingsSearchEntry {
                section: SettingsSection::HistoryAndPaste,
                item_idx: 3,
                title: t.pick("Default File Export Folder", "ファイル保存先の既定フォルダー", "默认文件导出文件夹", "기본 파일 저장 폴더"),
                description: t.pick(
                    "Destination folder for Save to File and kopipe export",
                    "ファイル保存（Ctrl+Shift+S）と kopipe export の出力先",
                    "保存为文件与 kopipe export 的输出目录",
                    "파일 저장과 kopipe export의 저장 폴더",
                ),
                keywords: "export folder directory downloads desktop documents pictures 保存先 导出 저장",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 0,
                title: t.pick(
                    "Tailscale Sync",
                    "Tailscale 同期",
                    "Tailscale 同步",
                    "Tailscale 동기화",
                ),
                description: t.pick(
                    "Enable offline-first multi-machine sync over Tailscale (secrets never sync)",
                    "Tailscale 経由のオフライン対応マルチマシン同期を有効化（シークレットは対象外）",
                    "启用基于 Tailscale 的离线优先多机同步（密钥永不同步）",
                    "Tailscale 기반 오프라인 우선 멀티머신 동기화 활성화(시크릿 제외)",
                ),
                keywords: "sync tailscale multi machine remote offline 同期 同步 동기화",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 1,
                title: t.pick(
                    "Sync Machine Role",
                    "同期ロール（Client / Hub）",
                    "同步角色（Client / Hub）",
                    "동기화 역할 (Client / Hub)",
                ),
                description: t.pick(
                    "Run this machine as a Sync Client or central Sync Hub",
                    "このマシンを Client または中央の Hub として動作させる",
                    "将此设备设为同步客户端或中心 Hub",
                    "이 머신을 동기화 클라이언트 또는 중앙 Hub로 설정",
                ),
                keywords: "sync role hub client tailscale ロール 角色 역할",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 2,
                title: t.pick(
                    "Sync Interval",
                    "同期間隔",
                    "同步间隔",
                    "동기화 간격",
                ),
                description: t.pick(
                    "Background polling interval for Sync Clients",
                    "Client モードのバックグラウンド同期間隔",
                    "客户端后台同步轮询间隔",
                    "클라이언트 백그라운드 동기화 주기",
                ),
                keywords: "sync interval seconds polling 間隔 间隔 간격",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 3,
                title: t.pick(
                    "Sync Clipboard History",
                    "クリップボード履歴を同期",
                    "同步剪贴板历史",
                    "클립보드 기록 동기화",
                ),
                description: t.pick(
                    "Sync clipboard items and Later notes across machines",
                    "コピー履歴と「後で貼る」メモをマシン間で同期",
                    "在多台设备间同步剪贴板历史和稍后粘贴笔记",
                    "기기 간 클립보드 기록 및 나중에 붙여넣기 메모 동기화",
                ),
                keywords: "sync history clipboard later notes 履歴 歴史 历史 기록",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 4,
                title: t.pick(
                    "Sync Snippets & Folders",
                    "スニペットとフォルダーを同期",
                    "同步片段与文件夹",
                    "스니펫 및 폴더 동기화",
                ),
                description: t.pick(
                    "Keep reusable snippets and folder structure in sync",
                    "スニペットとフォルダー構成をマシン間で同期",
                    "同步常用片段和文件夹结构",
                    "재사용 스니펫과 폴더 구조 동기화",
                ),
                keywords: "sync snippets folders templates スニペット 片段 스니펫",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 5,
                title: t.pick(
                    "Sync Context Bundles",
                    "コンテキストバンドルを同期",
                    "同步上下文包",
                    "컨텍스트 번들 동기화",
                ),
                description: t.pick(
                    "Sync saved drafts and shared bundle snapshots",
                    "保存済みバンドルと共有スナップショットを同期",
                    "同步已保存的草稿和共享上下文包快照",
                    "저장된 초안과 공유 번들 스냅샷 동기화",
                ),
                keywords: "sync bundles shared notes バンドル 上下文包 번들",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 6,
                title: t.pick(
                    "Sync Shell History",
                    "シェル履歴を同期",
                    "同步终端历史",
                    "셸 기록 동기화",
                ),
                description: t.pick(
                    "Share non-secret shell commands recorded by kopipe",
                    "kopipe が記録した機密以外のシェルコマンドを同期",
                    "同步 kopipe 记录的非敏感终端命令",
                    "kopipe가 기록한 비민감 셸 명령어 동기화",
                ),
                keywords: "sync shell history commands terminal シェル 终端 셸",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 7,
                title: t.pick(
                    "Auto-Copy Remote Clips",
                    "他マシンの最新コピーを自動反映",
                    "自动复制远端最新剪贴项",
                    "원격 최신 클립 자동 복사",
                ),
                description: t.pick(
                    "Write newest synced remote clip directly to the local OS clipboard",
                    "他マシンから同期された最新コピーをローカルのクリップボードへ自動コピー",
                    "将同步到的最新远端内容直接写入本地系统剪贴板",
                    "동기화된 최신 원격 항목을 로컬 OS 클립보드에 자동 반영",
                ),
                keywords: "sync auto copy remote clipboard 自動コピー 自动复制 자동 복사",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 8,
                title: t.pick(
                    "Sync Event Log Retention",
                    "同期イベントログの保持期間",
                    "同步事件日志保留期限",
                    "동기화 이벤트 로그 보관 기간",
                ),
                description: t.pick(
                    "Days to keep already-synced events before automatic compaction",
                    "同期済みイベントを自動コンパクションするまでの保持日数",
                    "自动压缩前保留已同步事件的天数",
                    "자동 압축 전 동기화된 이벤트를 보관할 일수",
                ),
                keywords: "sync compact retention days log events 保持期間 コンパクション 压缩 보관",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 9,
                title: t.pick(
                    "Sync Event Log Max Events",
                    "同期イベントログの保持上限",
                    "同步事件日志最大条数",
                    "동기화 이벤트 로그 최대 건수",
                ),
                description: t.pick(
                    "Maximum synced events kept before compacting oldest entries",
                    "古い同期済みイベントを自動整理するまでの最大件数",
                    "压缩旧条目之前保留的最大已同步事件数",
                    "오래된 항목을 압축하기 전 유지할 최대 동기화 이벤트 수",
                ),
                keywords: "sync compact max events limit cap 上限 最大 최대",
            },
        ]
    }

    pub(crate) fn filtered_settings_search(&self) -> Vec<SettingsSearchEntry> {
        let q = self.settings_query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let matcher = KopipeMatcher::with_romaji(q, self.app.config.features.romaji_search);
        let q_lower = q.to_lowercase();
        let mut ranked: Vec<(u8, usize, SettingsSearchEntry)> = self
            .settings_search_catalog()
            .into_iter()
            .enumerate()
            .filter_map(|(ord, entry)| {
                let title_match = matcher.matches_text(entry.title);
                let desc_match = matcher.matches_text(entry.description);
                let kw_match = matcher.matches_text(entry.keywords)
                    || entry.keywords.to_lowercase().contains(&q_lower);
                if !(title_match || desc_match || kw_match) {
                    return None;
                }
                let rank = if entry.title.to_lowercase().starts_with(&q_lower) {
                    0
                } else if title_match {
                    1
                } else if desc_match {
                    2
                } else {
                    3
                };
                Some((rank, ord, entry))
            })
            .collect();
        ranked.sort_by_key(|(rank, ord, _)| (*rank, *ord));
        ranked.into_iter().map(|(_, _, e)| e).collect()
    }

    pub(crate) fn sync_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = search_text(&self.settings_search_input, &self.settings_query, window, cx);
        if self.settings_query != typed.as_ref() {
            self.settings_query = typed.to_string();
            self.settings_search_idx = 0;
            cx.notify();
        }
    }

    pub(crate) fn settings_clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_query.clear();
        self.settings_search_idx = 0;
        if !self.settings_search_input.read(cx).value().is_empty() {
            self.settings_search_input
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    pub(crate) fn settings_focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.settings_search_input.focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    pub(crate) fn settings_move_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.filtered_settings_search().len();
        if len == 0 {
            self.settings_search_idx = 0;
            return;
        }
        self.settings_search_idx = step_index(self.settings_search_idx.min(len - 1), len, delta);
        cx.notify();
    }

    pub(crate) fn settings_jump_selected_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matches = self.filtered_settings_search();
        let Some(entry) = matches.get(self.settings_search_idx.min(matches.len().saturating_sub(1)))
        else {
            return;
        };
        let section = entry.section;
        let item_idx = entry.item_idx;
        self.settings_jump_to(section, item_idx, window, cx);
    }

    fn settings_jump_to(
        &mut self,
        section: SettingsSection,
        item_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_clear_search(window, cx);
        self.settings_section = section;
        let max_idx = self.settings_item_count().saturating_sub(1);
        self.settings_focus_idx = item_idx.min(max_idx);
        self.settings_scroll.scroll_to_item(self.settings_focus_idx);
        let focus = self.settings_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    fn setting_card(
        &self,
        idx: usize,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        value: SettingValue,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let focused = idx == self.settings_focus_idx;
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        let inner_bg = self.inner_alpha();
        let pill_hover = hex_alpha(palette.selection_bg, 0.6);

        let control: AnyElement = match value {
            SettingValue::Toggle(enabled) => {
                let (bg, fg, border, icon, label) = if enabled {
                    (
                        palette.accent,
                        palette.background,
                        palette.accent,
                        icons::TOGGLE_ON,
                        self.l10n().enabled_label(),
                    )
                } else {
                    (
                        palette.background,
                        palette.muted,
                        palette.border,
                        icons::TOGGLE_OFF,
                        self.l10n().off_label(),
                    )
                };
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .bg(rgb(bg))
                    .border_color(rgb(border))
                    .text_color(rgb(fg))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icons::icon_glyph(icon, rgb(fg)))
                    .child(label)
                    .into_any_element()
            }
            SettingValue::Choice(label) => div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_md()
                .border_1()
                .bg(inner_bg)
                .border_color(rgb(palette.border))
                .text_color(rgb(palette.accent))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent)))
                .into_any_element(),
            SettingValue::Segmented { options, on_pick } => {
                let accent = palette.accent;
                let bg_on_accent = palette.background;
                let fg_muted = palette.muted;
                let fg_norm = palette.foreground;
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap_0p5()
                    .p_0p5()
                    .rounded_md()
                    .bg(inner_bg)
                    .border_1()
                    .border_color(hex_alpha(palette.border, 0.8))
                    .children(options.into_iter().enumerate().map(|(oi, (label, active))| {
                        div()
                            .id((id, oi))
                            .test_support()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .text_xs()
                            .whitespace_nowrap()
                            .bg(if active {
                                rgb(accent)
                            } else {
                                rgba(0)
                            })
                            .text_color(if active {
                                rgb(bg_on_accent)
                            } else {
                                rgb(fg_muted)
                            })
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .cursor_pointer()
                            .when(!active, |el| {
                                el.hover(move |s| s.bg(pill_hover).text_color(rgb(fg_norm)))
                            })
                            .active(|s| s.opacity(0.78))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.settings_focus_idx = idx;
                                on_pick(this, oi);
                                this.settings_status = None;
                                let focus = this.settings_focus.clone();
                                window.focus(&focus, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(label)
                    }))
                    .into_any_element()
            }
        };

        div()
            .id(id)
            .test_support()
            .flex_shrink_0()
            .w_full()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(if focused { hover_bg } else { self.surface_alpha() })
            .border_1()
            .border_color(if focused {
                rgb(palette.accent)
            } else {
                rgb(palette.border)
            })
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.92))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.settings_focus_idx = idx;
                this.settings_activate_focused_item(window, cx);
                let focus = this.settings_focus.clone();
                window.focus(&focus, cx);
            }))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.foreground))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted))
                            .child(description),
                    ),
            )
            .child(control)
            .into_any_element()
    }

    fn settings_item_count(&self) -> usize {
        match self.settings_section {
            SettingsSection::Appearance => 5,
            SettingsSection::TabsAndLayout => {
                let (enabled, disabled) = self.settings_tab_lists();
                3 + enabled.len() + disabled.len()
            }
            SettingsSection::Features => 7,
            SettingsSection::PrivacyAndSecrets => 3,
            SettingsSection::AgentAndMcp => 8,
            SettingsSection::HistoryAndPaste => 4,
            SettingsSection::Sync => 10,
        }
    }

    pub(crate) fn settings_select_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.settings_section = section;
        self.settings_focus_idx = 0;
        self.settings_scroll.scroll_to_item(0);
        cx.notify();
    }

    pub(crate) fn settings_move_section(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = step_index(self.settings_section as usize, SettingsSection::ALL.len(), delta);
        self.settings_select_section(SettingsSection::ALL[next], cx);
    }

    pub(crate) fn settings_move_item(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.settings_item_count();
        if len == 0 {
            return;
        }
        let next = step_index(self.settings_focus_idx.min(len - 1), len, delta);
        self.settings_focus_idx = next;
        self.settings_scroll.scroll_to_item(next);
        cx.notify();
    }

    fn settings_cards(&self) -> impl ParentElement + Styled + IntoElement + use<> {
        div()
            .id("settings-cards")
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .pr_2()
            .pb_2()
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll)
            .test_support()
    }

    pub(crate) fn settings_activate_focused_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = self
            .settings_focus_idx
            .min(self.settings_item_count().saturating_sub(1));
        if self.settings_section == SettingsSection::TabsAndLayout && idx >= 3 {
            let (enabled, disabled) = self.settings_tab_lists();
            let tab_pos = idx - 3;
            if let Some(tab_id) = enabled.get(tab_pos) {
                if self.settings_draft.ui.tabs.len() > 1 {
                    self.settings_draft
                        .ui
                        .tabs
                        .retain(|t| !t.eq_ignore_ascii_case(tab_id));
                    self.settings_status = None;
                }
            } else if let Some(tab_id) = disabled.get(tab_pos.saturating_sub(enabled.len())) {
                self.settings_draft.ui.tabs.push(tab_id.clone());
                self.settings_status = None;
            }
            cx.notify();
            return;
        }
        self.settings_step_focused_item(1, window, cx);
    }

    pub(crate) fn settings_step_focused_item(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = self
            .settings_focus_idx
            .min(self.settings_item_count().saturating_sub(1));
        match (self.settings_section, idx) {
            (SettingsSection::Appearance, APPEAR_LANGUAGE) => {
                let langs = ["auto", "en", "ja", "zh", "ko"];
                let cur = self.settings_draft.ui.language.trim().to_ascii_lowercase();
                let pos = langs.iter().position(|&c| c == cur).unwrap_or(0);
                self.settings_draft.ui.language =
                    langs[step_index(pos, langs.len(), delta)].to_string();
            }
            (SettingsSection::Appearance, APPEAR_FONT_SIZE) => {
                let sizes = [13.0f32, 14.0, 16.0, 18.0, 20.0];
                let cur = self.settings_draft.ui.clamped_font_size();
                let pos = sizes
                    .iter()
                    .position(|&v| (v - cur).abs() < 0.5)
                    .unwrap_or(2);
                self.set_draft_font_size(sizes[step_index(pos, sizes.len(), delta)], window, cx);
            }
            (SettingsSection::Appearance, APPEAR_WINDOW_SIZE) => {
                let presets = [
                    (820.0f32, 540.0f32),
                    (1060.0, 680.0),
                    (1260.0, 780.0),
                    (1440.0, 880.0),
                ];
                let cw = self.settings_draft.ui.clamped_width();
                let ch = self.settings_draft.ui.clamped_height();
                let pos = presets
                    .iter()
                    .position(|&(w, h)| (w - cw).abs() < 15.0 && (h - ch).abs() < 15.0)
                    .unwrap_or(1);
                let (nw, nh) = presets[step_index(pos, presets.len(), delta)];
                self.set_draft_window_size(nw, nh, cx);
            }
            (SettingsSection::Appearance, APPEAR_OPACITY) => {
                let steps = [1.0f32, 0.90, 0.80, 0.70, 0.60];
                let cur = self.settings_draft.theme.opacity;
                let pos = steps
                    .iter()
                    .position(|&v| (v - cur).abs() < 0.03)
                    .unwrap_or(1);
                let next = steps[step_index(pos, steps.len(), delta)];
                self.settings_draft.theme.opacity = next;
                self.preview_opacity = next;
            }
            (SettingsSection::Appearance, APPEAR_THEME) => {
                let cur = self.settings_draft.theme.preset.to_ascii_lowercase();
                let pos = THEME_PRESETS
                    .iter()
                    .position(|(id, _)| *id == cur || (*id == "auto" && cur == "omarchy"))
                    .unwrap_or(0);
                let next_id = THEME_PRESETS[step_index(pos, THEME_PRESETS.len(), delta)]
                    .0
                    .to_string();
                self.settings_draft.theme.preset = next_id.clone();
                self.palette = crate::popup_palette(
                    &next_id,
                    kopipe_platform::load_platform_theme(),
                    cx,
                );
            }
            (SettingsSection::TabsAndLayout, 0) => {
                let positions = ["cursor", "mouse", "center"];
                let cur = self.settings_draft.ui.position.to_ascii_lowercase();
                let pos = positions.iter().position(|&p| p == cur).unwrap_or(0);
                self.settings_draft.ui.position =
                    positions[step_index(pos, positions.len(), delta)].to_string();
            }
            (SettingsSection::TabsAndLayout, 1) => {
                self.settings_draft.ui.compact_mode = !self.settings_draft.ui.compact_mode;
            }
            (SettingsSection::TabsAndLayout, 2) => {
                self.settings_draft.ui.pins_first = !self.settings_draft.ui.pins_first;
            }
            (SettingsSection::TabsAndLayout, idx) if idx >= 3 => {
                let (enabled, _) = self.settings_tab_lists();
                let tab_pos = idx - 3;
                if let Some(tab_id) = enabled.get(tab_pos)
                    && let Some(pos) = self
                        .settings_draft
                        .ui
                        .tabs
                        .iter()
                        .position(|t| t.eq_ignore_ascii_case(tab_id))
                {
                    if delta < 0 && pos > 0 {
                        self.settings_draft.ui.tabs.swap(pos, pos - 1);
                        self.settings_focus_idx = idx.saturating_sub(1);
                    } else if delta > 0 && pos + 1 < self.settings_draft.ui.tabs.len() {
                        self.settings_draft.ui.tabs.swap(pos, pos + 1);
                        self.settings_focus_idx = idx + 1;
                    }
                }
            }
            (SettingsSection::Features, 0) => {
                self.settings_draft.features.romaji_search =
                    !self.settings_draft.features.romaji_search;
            }
            (SettingsSection::Features, 1) => {
                self.settings_draft.features.auto_paste = !self.settings_draft.features.auto_paste;
            }
            (SettingsSection::Features, 2) => {
                self.settings_draft.features.shell_history =
                    !self.settings_draft.features.shell_history;
            }
            (SettingsSection::Features, 3) => {
                self.settings_draft.features.recent_files =
                    !self.settings_draft.features.recent_files;
            }
            (SettingsSection::Features, 4) => {
                self.settings_draft.features.color_picker =
                    !self.settings_draft.features.color_picker;
            }
            (SettingsSection::Features, 5) => {
                self.settings_draft.features.image_editor =
                    !self.settings_draft.features.image_editor;
            }
            (SettingsSection::Features, 6) => {
                self.settings_draft.features.link_prefetch =
                    !self.settings_draft.features.link_prefetch;
            }
            (SettingsSection::PrivacyAndSecrets, 0) => {
                self.settings_draft.privacy.secret_detection =
                    !self.settings_draft.privacy.secret_detection;
            }
            (SettingsSection::PrivacyAndSecrets, 1) => {
                self.settings_draft.privacy.password_manager_policy = cycle_step(
                    self.settings_draft.privacy.password_manager_policy,
                    &[PasswordManagerPolicy::Skip, PasswordManagerPolicy::Quarantine],
                    delta,
                );
            }
            (SettingsSection::PrivacyAndSecrets, 2) => {
                self.settings_draft.privacy.secret_ttl_hours = cycle_step(
                    self.settings_draft.privacy.secret_ttl_hours,
                    &[1, 6, 24, 168, 0],
                    delta,
                );
            }
            (SettingsSection::AgentAndMcp, 0) => {
                self.settings_draft.mcp.secret_access_policy = cycle_step(
                    self.settings_draft.mcp.secret_access_policy,
                    &[
                        SecretAccessPolicy::Ask,
                        SecretAccessPolicy::AllowSession,
                        SecretAccessPolicy::Deny,
                    ],
                    delta,
                );
            }
            (SettingsSection::AgentAndMcp, 1) => {
                self.settings_draft.mcp.default_read_only =
                    !self.settings_draft.mcp.default_read_only;
            }
            (SettingsSection::AgentAndMcp, 2) => {
                self.settings_draft.agent_capture.enabled =
                    !self.settings_draft.agent_capture.enabled;
            }
            (SettingsSection::AgentAndMcp, 3) => {
                self.settings_draft.agent_capture.copy_response_to_clipboard =
                    !self.settings_draft.agent_capture.copy_response_to_clipboard;
            }
            (SettingsSection::AgentAndMcp, 4) => {
                self.settings_draft.agent_capture.copy_prompt_to_clipboard =
                    !self.settings_draft.agent_capture.copy_prompt_to_clipboard;
            }
            (SettingsSection::AgentAndMcp, 5) => {
                self.settings_draft.mcp.tailscale_enabled =
                    !self.settings_draft.mcp.tailscale_enabled;
            }
            (SettingsSection::AgentAndMcp, 6) => {
                self.settings_draft.mcp.tailscale_read_only =
                    !self.settings_draft.mcp.tailscale_read_only;
            }
            (SettingsSection::AgentAndMcp, 7) => {
                self.settings_draft.mcp.tailscale_bundle_only =
                    !self.settings_draft.mcp.tailscale_bundle_only;
            }
            (SettingsSection::HistoryAndPaste, 0) => {
                self.settings_draft.paste.default_action = cycle_step(
                    self.settings_draft.paste.default_action,
                    &[DefaultPasteAction::Paste, DefaultPasteAction::CopyOnly],
                    delta,
                );
            }
            (SettingsSection::HistoryAndPaste, 1) => {
                self.settings_draft.history.max_history_items = cycle_step(
                    self.settings_draft.history.max_history_items,
                    &[500, 1000, 2500, 5000],
                    delta,
                );
            }
            (SettingsSection::HistoryAndPaste, 2) => {
                self.settings_draft.history.retention_days = cycle_step(
                    self.settings_draft.history.retention_days,
                    &[7, 30, 90, 365],
                    delta,
                );
            }
            (SettingsSection::HistoryAndPaste, 3) => {
                let dirs = ["~/Downloads", "~/Desktop", "~/Documents", "~/Pictures"];
                let pos = dirs
                    .iter()
                    .position(|&d| d == self.settings_draft.ui.export_dir.as_str())
                    .unwrap_or(3);
                self.settings_draft.ui.export_dir =
                    dirs[step_index(pos, dirs.len(), delta)].to_string();
            }
            (SettingsSection::Sync, 0) => {
                self.settings_draft.sync.enabled = !self.settings_draft.sync.enabled;
            }
            (SettingsSection::Sync, 1) => {
                self.settings_draft.sync.role = cycle_step(
                    self.settings_draft.sync.role,
                    &[SyncRole::Client, SyncRole::Hub],
                    delta,
                );
            }
            (SettingsSection::Sync, 2) => {
                self.settings_draft.sync.interval_secs = cycle_step(
                    self.settings_draft.sync.interval_secs,
                    &[5, 15, 30, 60],
                    delta,
                );
            }
            (SettingsSection::Sync, 3) => {
                self.settings_draft.sync.sync_history = !self.settings_draft.sync.sync_history;
            }
            (SettingsSection::Sync, 4) => {
                self.settings_draft.sync.sync_snippets = !self.settings_draft.sync.sync_snippets;
            }
            (SettingsSection::Sync, 5) => {
                self.settings_draft.sync.sync_bundles = !self.settings_draft.sync.sync_bundles;
            }
            (SettingsSection::Sync, 6) => {
                self.settings_draft.sync.sync_shell_history =
                    !self.settings_draft.sync.sync_shell_history;
            }
            (SettingsSection::Sync, 7) => {
                self.settings_draft.sync.auto_copy_remote =
                    !self.settings_draft.sync.auto_copy_remote;
            }
            (SettingsSection::Sync, 8) => {
                self.settings_draft.sync.event_retention_days = cycle_step(
                    self.settings_draft.sync.event_retention_days,
                    &[7, 30, 90, 0],
                    delta,
                );
            }
            (SettingsSection::Sync, 9) => {
                self.settings_draft.sync.max_sync_events = cycle_step(
                    self.settings_draft.sync.max_sync_events,
                    &[2_000, 10_000, 50_000, 0],
                    delta,
                );
            }
            _ => {}
        }
        self.settings_status = None;
        cx.notify();
    }

    pub(crate) fn set_draft_font_size(
        &mut self,
        font_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clamped = font_size.clamp(UiConfig::MIN_FONT_SIZE, UiConfig::MAX_FONT_SIZE);
        self.settings_draft.ui.font_size = clamped;
        self.settings_status = None;
        self.set_preview_font_size(clamped, window, cx);
    }

    pub(crate) fn set_draft_window_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        let w = width.clamp(UiConfig::MIN_WIDTH, UiConfig::MAX_WIDTH);
        let h = height.clamp(UiConfig::MIN_HEIGHT, UiConfig::MAX_HEIGHT);
        self.settings_draft.ui.width = w;
        self.settings_draft.ui.height = h;
        self.settings_status = None;
        self.set_preview_window_size(w, h, cx);
    }

    fn settings_section_modified(&self, sec: SettingsSection) -> bool {
        let d = &self.settings_draft;
        let c = &self.app.config;
        match sec {
            SettingsSection::Appearance => {
                d.ui.language != c.ui.language
                    || (d.ui.font_size - c.ui.font_size).abs() > 0.1
                    || (d.ui.width - c.ui.width).abs() > 1.0
                    || (d.ui.height - c.ui.height).abs() > 1.0
                    || (d.theme.opacity - c.theme.opacity).abs() > 0.01
                    || d.theme.preset != c.theme.preset
            }
            SettingsSection::TabsAndLayout => {
                d.ui.tabs != c.ui.tabs
                    || d.ui.default_tab != c.ui.default_tab
                    || d.ui.position != c.ui.position
                    || d.ui.compact_mode != c.ui.compact_mode
                    || d.ui.pins_first != c.ui.pins_first
            }
            SettingsSection::Features => d.features != c.features,
            SettingsSection::PrivacyAndSecrets => d.privacy != c.privacy,
            SettingsSection::AgentAndMcp => {
                d.mcp != c.mcp || d.agent_capture != c.agent_capture
            }
            SettingsSection::HistoryAndPaste => {
                d.paste != c.paste
                    || d.history != c.history
                    || d.ui.export_dir != c.ui.export_dir
            }
            SettingsSection::Sync => d.sync != c.sync,
        }
    }

    pub(crate) fn save_settings_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match backend::save_and_reload_config(&self.app.config, &self.settings_draft) {
            Ok(()) => {
                self.apply_config(self.settings_draft.clone(), window, cx);
                self.settings_status = None;
                self.show_toast(
                    self.l10n().pick(
                        "Settings saved",
                        "設定を保存しました",
                        "设置已保存",
                        "설정을 저장했습니다",
                    ),
                    cx,
                );
            }
            Err(err) => {
                self.settings_status = Some(self.config_save_failed(&err));
            }
        }
        cx.notify();
    }

    fn render_settings_search_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let matches = self.filtered_settings_search();
        let selected = self
            .settings_search_idx
            .min(matches.len().saturating_sub(1));
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        let romaji = self.app.config.features.romaji_search;

        if matches.is_empty() {
            return div()
                .flex_1()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_2p5()
                .child(
                    div()
                        .text_2xl()
                        .text_color(rgb(palette.muted))
                        .opacity(0.65)
                        .child(icons::SEARCH),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette.muted))
                        .child(t.pick(
                            "No matching settings",
                            "一致する設定がありません",
                            "没有匹配的设置项",
                            "일치하는 설정이 없습니다",
                        )),
                )
                .child(
                    chrome::button(
                        "settings-clear-search-btn",
                        icons::CLOSE,
                        t.pick("Clear search", "検索をクリア", "清除搜索", "검색 지우기"),
                        Some("Esc"),
                        chrome::ButtonTone::Secondary,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_clear_search(window, cx);
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    })),
                )
                .into_any_element();
        }

        div()
            .id("settings-search-results")
            .test_support()
            .v_flex()
            .flex_1()
            .min_h_0()
            .gap_1p5()
            .overflow_y_scroll()
            .pr_2()
            .children(matches.into_iter().enumerate().map(|(i, entry)| {
                let is_sel = i == selected;
                let section = entry.section;
                let item_idx = entry.item_idx;
                div()
                    .id(("settings-search-row", i))
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(if is_sel {
                        self.selection_alpha()
                    } else {
                        self.surface_alpha()
                    })
                    .border_1()
                    .border_color(if is_sel {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .when(!is_sel, |el| el.hover(move |s| s.bg(hover_bg)))
                    .active(|s| s.opacity(0.85))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_jump_to(section, item_idx, window, cx);
                    }))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_sel {
                                        rgb(palette.selection_fg)
                                    } else {
                                        rgb(palette.foreground)
                                    })
                                    .child(highlight::match_text(
                                        entry.title.to_string(),
                                        &self.settings_query,
                                        palette,
                                        romaji,
                                        is_sel,
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .truncate()
                                    .child(highlight::match_text(
                                        entry.description.to_string(),
                                        &self.settings_query,
                                        palette,
                                        romaji,
                                        is_sel,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(hex_alpha(palette.border, 0.7))
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(icons::icon_glyph(
                                        icons::settings_section_icon(section),
                                        rgb(palette.accent),
                                    ))
                                    .child(t.settings_section_label(section as usize)),
                            )
                            .when(is_sel, |el| {
                                el.child(chrome::kbd_chip("Enter", false, palette))
                            }),
                    )
            }))
            .into_any_element()
    }

    pub(crate) fn render_settings_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let section = self.settings_section;
        let has_changes = self.settings_draft != self.app.config;
        let searching = !self.settings_query.trim().is_empty();
        let config_path = kopipe_core::default_config_path().display().to_string();

        let body_content = if searching {
            self.render_settings_search_results(cx)
        } else {
            match section {
                SettingsSection::Appearance => self.render_settings_appearance_section(cx),
                SettingsSection::TabsAndLayout => self.render_settings_tabs_section(cx),
                SettingsSection::Features => self.render_settings_features_section(cx),
                SettingsSection::PrivacyAndSecrets => self.render_settings_privacy_section(cx),
                SettingsSection::AgentAndMcp => self.render_settings_agent_section(cx),
                SettingsSection::HistoryAndPaste => self.render_settings_history_section(cx),
                SettingsSection::Sync => self.render_settings_sync_section(cx),
            }
        };

        div()
            .id("kopipe-settings-view")
            .key_context("KopipeSettings")
            .track_focus(&self.settings_focus)
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.foreground))
                            .child(icons::icon_glyph(icons::SETTINGS, rgb(palette.accent)))
                            .child(t.settings_title()),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .when(has_changes && self.settings_status.is_none(), |el| {
                                el.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(hex_alpha(palette.accent, 0.14))
                                        .border_1()
                                        .border_color(hex_alpha(palette.accent, 0.45))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.accent))
                                        .child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(rgb(palette.accent)),
                                        )
                                        .child(t.unsaved_changes()),
                                )
                            })
                            .when_some(self.settings_status.clone(), |el, msg| {
                                el.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(self.surface_alpha())
                                        .border_1()
                                        .border_color(hex_alpha(palette.accent, 0.45))
                                        .text_xs()
                                        .text_color(rgb(palette.accent))
                                        .child(msg),
                                )
                            })
                            .child(
                                div()
                                    .key_context("KopipeSettingsSearch")
                                    .w(px(250.0))
                                    .child(
                                        Input::new(&self.settings_search_input)
                                            .id("settings-search-input")
                                            .small()
                                            .cleanable(true),
                                    ),
                            ),
                    ),
            )
            // Sidebar + Section content
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .gap_4()
                    // Left section navigation
                    .child(
                        div()
                            .flex_shrink_0()
                            .v_flex()
                            .w(px(
                                (226.0 * (self.preview_font_size / 16.0)).clamp(204.0, 290.0),
                            ))
                            .h_full()
                            .gap_1()
                            .p_1p5()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(palette.border))
                            .children(SettingsSection::ALL.iter().copied().map(|sec| {
                                let active = !searching && sec == section;
                                let hover_bg = hex_alpha(palette.selection_bg, 0.45);
                                let key_label = format!("^{}", sec as usize + 1);
                                div()
                                    .id(("settings-nav", sec as usize))
                                    .flex_shrink_0()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .px_2()
                                    .py_2()
                                    .rounded_md()
                                    .bg(if active {
                                        self.selection_alpha()
                                    } else {
                                        rgba(0)
                                    })
                                    .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
                                    .active(|s| s.opacity(0.8))
                                    .border_l_2()
                                    .border_color(if active {
                                        rgb(palette.accent)
                                    } else {
                                        rgba(0)
                                    })
                                    .text_sm()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        rgb(palette.selection_fg)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.settings_clear_search(window, cx);
                                        this.settings_select_section(sec, cx);
                                        let focus = this.settings_focus.clone();
                                        window.focus(&focus, cx);
                                    }))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(icons::icon_glyph(
                                                icons::settings_section_icon(sec),
                                                if active {
                                                    rgb(palette.accent)
                                                } else {
                                                    rgb(palette.muted)
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .child(t.settings_section_label(sec as usize)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .when(self.settings_section_modified(sec), |el| {
                                                el.child(
                                                    div()
                                                        .w(px(6.0))
                                                        .h(px(6.0))
                                                        .rounded_full()
                                                        .bg(rgb(palette.accent)),
                                                )
                                            })
                                            .child(chrome::kbd_chip(&key_label, false, palette)),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .gap_2p5()
                            .when(!searching, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .v_flex()
                                        .gap_0p5()
                                        .pb_1()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.foreground))
                                                .child(icons::icon_glyph(
                                                    icons::settings_section_icon(section),
                                                    rgb(palette.accent),
                                                ))
                                                .child(t.settings_section_label(section as usize)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.muted))
                                                .child(
                                                    t.settings_section_subtitle(section as usize),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.accent))
                                                .opacity(0.85)
                                                .child(t.settings_kbd_hint()),
                                        ),
                                )
                            })
                            .child(body_content),
                    ),
            )
            // Bottom action bar
            .child(
                div()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(palette.border))
                    .text_xs()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                chrome::button(
                                    "settings-open-file",
                                    icons::FILE_EDIT,
                                    t.pick(
                                        "Open config.toml",
                                        "config.toml を開く",
                                        "打开 config.toml",
                                        "config.toml 열기",
                                    ),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_xs()
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(config_path.clone())
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(|_, _, _, _| {
                                    backend::open_config_file();
                                })),
                            )
                            .child(
                                chrome::button(
                                    "settings-reset",
                                    icons::RESTORE,
                                    t.reset_defaults(),
                                    None,
                                    chrome::ButtonTone::Ghost,
                                    palette,
                                )
                                .text_xs()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let defaults = KopipeConfig::default();
                                    this.preview_opacity =
                                        defaults.theme.opacity.clamp(0.55, 1.0);
                                    this.palette = crate::popup_palette(
                                        &defaults.theme.preset,
                                        kopipe_platform::load_platform_theme(),
                                        cx,
                                    );
                                    this.set_preview_font_size(
                                        defaults.ui.clamped_font_size(),
                                        window,
                                        cx,
                                    );
                                    this.set_preview_window_size(
                                        defaults.ui.clamped_width(),
                                        defaults.ui.clamped_height(),
                                        cx,
                                    );
                                    this.settings_draft = defaults;
                                    this.settings_status = Some(
                                        t.pick(
                                            "Defaults loaded — press Ctrl+S to save",
                                            "初期設定を読み込みました。Ctrl+S で保存して適用します",
                                            "已载入默认设置，按 Ctrl+S 保存并应用",
                                            "기본값을 불러왔습니다. Ctrl+S로 저장 및 적용하세요",
                                        )
                                        .to_string(),
                                    );
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                chrome::button(
                                    "settings-cancel",
                                    icons::CLOSE,
                                    t.close(),
                                    Some("Esc"),
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_xs()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_settings_discard_preview(window, cx);
                                })),
                            )
                            .child(
                                chrome::button(
                                    "settings-save",
                                    icons::CHECK,
                                    t.save_and_apply(),
                                    Some("Ctrl+S"),
                                    chrome::ButtonTone::Primary,
                                    palette,
                                )
                                .text_xs()
                                .when(!has_changes, |el| el.opacity(0.85))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_settings_draft(window, cx);
                                })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn option_pill(
        &self,
        id: (&'static str, usize),
        label: &'static str,
        active: bool,
    ) -> Stateful<Div> {
        let palette = &self.palette;
        let hover_bg = hex_alpha(palette.selection_bg, 0.5);
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(if active {
                rgb(palette.accent)
            } else {
                self.inner_alpha()
            })
            .border_1()
            .border_color(if active {
                rgb(palette.accent)
            } else {
                rgb(palette.border)
            })
            .text_color(if active {
                rgb(palette.background)
            } else {
                rgb(palette.foreground)
            })
            .text_xs()
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .cursor_pointer()
            .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
            .when(active, |el| el.hover(|s| s.opacity(0.92)))
            .active(|s| s.opacity(0.78))
            .child(label)
    }

    fn stepper_btn(&self, id: &'static str) -> Stateful<Div> {
        let palette = &self.palette;
        let hover_bg = hex_alpha(palette.selection_bg, 0.5);
        div()
            .id(id)
            .h_flex()
            .items_center()
            .justify_center()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(self.inner_alpha())
            .border_1()
            .border_color(rgb(palette.border))
            .text_color(rgb(palette.foreground))
            .text_xs()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.opacity(0.78))
    }

    fn render_settings_appearance_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let os_theme = kopipe_platform::load_platform_theme();
        let palette = &self.palette;
        let t = self.l10n();
        let draft = &self.settings_draft;
        let current_lang = draft.ui.language.trim().to_ascii_lowercase();
        let lang_options: [(&str, &str); 5] = [
            ("auto", t.pick("Auto (OS)", "自動 (OS)", "自动 (OS)", "자동 (OS)")),
            ("en", "English"),
            ("ja", "日本語"),
            ("zh", "中文"),
            ("ko", "한국어"),
        ];
        let current_preset = draft.theme.preset.to_ascii_lowercase();
        let current_opacity = draft.theme.opacity;
        let current_font_size = draft.ui.clamped_font_size();
        let current_width = draft.ui.clamped_width();
        let current_height = draft.ui.clamped_height();
        let font_size_steps: [(f32, &str); 5] = [
            (13.0, t.pick("13px Small", "13px 小", "13px 小", "13px 작게")),
            (14.0, t.pick("14px Compact", "14px やや小", "14px 紧凑", "14px 약간 작게")),
            (16.0, t.pick("16px Default", "16px 標準", "16px 默认", "16px 기본")),
            (18.0, t.pick("18px Large", "18px 大", "18px 大", "18px 크게")),
            (20.0, t.pick("20px XL", "20px 特大", "20px 特大", "20px 아주 크게")),
        ];
        let window_size_presets: [(f32, f32, &str); 4] = [
            (820.0, 540.0, t.pick("Compact (820×540)", "コンパクト (820×540)", "紧凑 (820×540)", "컴팩트 (820×540)")),
            (1060.0, 680.0, t.pick("Standard (1060×680)", "標準 (1060×680)", "标准 (1060×680)", "표준 (1060×680)")),
            (1260.0, 780.0, t.pick("Wide (1260×780)", "広め (1260×780)", "宽屏 (1260×780)", "넓게 (1260×780)")),
            (1440.0, 880.0, t.pick("Large (1440×880)", "大 (1440×880)", "大尺寸 (1440×880)", "크게 (1440×880)")),
        ];
        let opacity_steps: [(f32, &str); 5] = [
            (1.00, t.pick("100% Solid", "100% 不透明", "100% 不透明", "100% 불투명")),
            (0.90, t.pick("90% Subtle", "90% わずかに透過", "90% 微透", "90% 살짝 투명")),
            (0.80, t.pick("80% Glass", "80% ガラス", "80% 玻璃", "80% 유리")),
            (0.70, t.pick("70% Frosted", "70% すりガラス", "70% 磨砂", "70% 반투명")),
            (0.60, t.pick("60% Clear", "60% 強めに透過", "60% 高透", "60% 투명")),
        ];

        self.settings_cards()
            .gap_3()
            .child(
                div()
                    .id("appear-lang")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_LANGUAGE {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_LANGUAGE;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::TRANSLATE, rgb(palette.accent)))
                                    .child(t.language_title()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.language_desc()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(lang_options.into_iter().enumerate().map(
                                |(li, (code, label))| {
                                    let active = if code == "auto" {
                                        current_lang.is_empty() || current_lang == "auto"
                                    } else {
                                        current_lang == code
                                    };
                                    self.option_pill(("lang-opt", li), label, active).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.settings_focus_idx = 0;
                                            this.settings_draft.ui.language = code.to_string();
                                            this.settings_status = None;
                                            let focus = this.settings_focus.clone();
                                            window.focus(&focus, cx);
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .id("appear-font")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_FONT_SIZE {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_FONT_SIZE;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::FONT_SIZE, rgb(palette.accent)))
                                    .child(format!(
                                        "{} ({}px)",
                                        t.font_size_title(),
                                        current_font_size.round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.font_size_desc()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                self.stepper_btn("font-size-dec")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_focus_idx = 1;
                                        let next = this.settings_draft.ui.clamped_font_size() - 1.0;
                                        this.set_draft_font_size(next, window, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child(icons::icon_glyph(
                                        icons::SINGLE_LINE,
                                        rgb(palette.foreground),
                                    )),
                            )
                            .children(font_size_steps.into_iter().enumerate().map(
                                |(fi, (val, label))| {
                                    let active = (current_font_size - val).abs() < 0.25;
                                    self.option_pill(("font-size-opt", fi), label, active).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.settings_focus_idx = 1;
                                            this.set_draft_font_size(val, window, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                },
                            ))
                            .child(
                                self.stepper_btn("font-size-inc")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_focus_idx = 1;
                                        let next = this.settings_draft.ui.clamped_font_size() + 1.0;
                                        this.set_draft_font_size(next, window, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child(icons::icon_glyph(icons::PLUS, rgb(palette.foreground))),
                            ),
                    ),
            )
            .child(
                div()
                    .id("appear-window-size")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_WINDOW_SIZE {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_WINDOW_SIZE;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(icons::icon_glyph(icons::WINDOW, rgb(palette.accent)))
                                    .child(format!(
                                        "{} ({} × {})",
                                        t.window_size_title(),
                                        current_width.round() as u32,
                                        current_height.round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.window_size_desc()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(window_size_presets.into_iter().enumerate().map(
                                |(wi, (w, h, label))| {
                                    let active = (current_width - w).abs() < 10.0
                                        && (current_height - h).abs() < 10.0;
                                    self.option_pill(("win-size-preset", wi), label, active)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_focus_idx = 2;
                                            this.set_draft_window_size(w, h, cx);
                                            cx.stop_propagation();
                                        }))
                                },
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .text_xs()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_color(rgb(palette.muted))
                                            .child(format!("{}:", t.width_label())),
                                    )
                                    .child(
                                        self.stepper_btn("win-width-dec")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w =
                                                    this.settings_draft.ui.clamped_width() - 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("-80"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(self.inner_alpha())
                                            .text_color(rgb(palette.accent))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("{}px", current_width.round() as u32)),
                                    )
                                    .child(
                                        self.stepper_btn("win-width-inc")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w =
                                                    this.settings_draft.ui.clamped_width() + 80.0;
                                                let h = this.settings_draft.ui.clamped_height();
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("+80"),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_color(rgb(palette.muted))
                                            .child(format!("{}:", t.height_label())),
                                    )
                                    .child(
                                        self.stepper_btn("win-height-dec")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h =
                                                    this.settings_draft.ui.clamped_height() - 60.0;
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("-60"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(self.inner_alpha())
                                            .text_color(rgb(palette.accent))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("{}px", current_height.round() as u32)),
                                    )
                                    .child(
                                        self.stepper_btn("win-height-inc")
                                            .py_0p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_focus_idx = 2;
                                                let w = this.settings_draft.ui.clamped_width();
                                                let h =
                                                    this.settings_draft.ui.clamped_height() + 60.0;
                                                this.set_draft_window_size(w, h, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child("+60"),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .id("appear-opacity")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_OPACITY {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_OPACITY;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.foreground))
                                    .child(format!(
                                        "{} ({}%)",
                                        t.pick(
                                            "Window Translucency",
                                            "ウィンドウの透過度",
                                            "窗口透明度",
                                            "창 투명도",
                                        ),
                                        (current_opacity * 100.0).round() as u32
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.pick(
                                        "Adjust background translucency (pairs with compositor blur). Preview updates live.",
                                        "背景の透過度を調整します（OS やコンポジターのぼかしと組み合わせられます）。変更はすぐ反映されます。",
                                        "调整背景透明度（可配合系统或合成器模糊效果），修改会实时预览。",
                                        "배경 투명도를 조절합니다(OS 및 컴포지터 블러와 함께 사용 가능). 변경 사항이 바로 반영됩니다.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(opacity_steps.into_iter().enumerate().map(
                                |(oi, (val, label))| {
                                    let active = (current_opacity - val).abs() < 0.03;
                                    self.option_pill(("opacity-opt", oi), label, active).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.settings_focus_idx = 3;
                                            this.settings_draft.theme.opacity = val;
                                            this.preview_opacity = val;
                                            this.settings_status = None;
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .id("appear-theme")
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(if self.settings_focus_idx == APPEAR_THEME {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settings_focus_idx = APPEAR_THEME;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.muted))
                            .child(t.pick(
                                "COLOR THEME PRESET (LIVE PREVIEW)",
                                "カラーテーマ（プレビュー付き）",
                                "配色主题预设（实时预览）",
                                "색상 테마 프리셋 (실시간 미리보기)",
                            )),
                    )
                    .children(THEME_PRESETS.iter().copied().enumerate().map(
                        |(ti, (id, label))| {
                            let active = current_preset == id
                                || (id == "auto" && current_preset == "omarchy");
                            let sample = ThemePalette::resolve_with_preset(id, os_theme.clone());
                            let id_owned = id.to_string();
                            let hover_bg = hex_alpha(palette.selection_bg, 0.45);
                            div()
                                .id(("theme-preset", ti))
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(if active {
                                    self.selection_alpha()
                                } else {
                                    self.inner_alpha()
                                })
                                .hover(move |s| s.bg(hover_bg))
                                .active(|s| s.opacity(0.85))
                                .border_1()
                                .border_color(if active {
                                    rgb(palette.accent)
                                } else {
                                    hex_alpha(palette.border, 0.7)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.settings_focus_idx = 4;
                                    this.settings_draft.theme.preset = id_owned.clone();
                                    this.palette = crate::popup_palette(
                                        &id_owned,
                                        kopipe_platform::load_platform_theme(),
                                        cx,
                                    );
                                    this.settings_status = None;
                                    let focus = this.settings_focus.clone();
                                    window.focus(&focus, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded_sm()
                                                        .border_1()
                                                        .border_color(rgb(sample.border))
                                                        .bg(rgb(sample.background)),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded_sm()
                                                        .bg(rgb(sample.accent)),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(14.0))
                                                        .h(px(14.0))
                                                        .rounded_sm()
                                                        .bg(rgb(sample.foreground)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(if active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(rgb(palette.foreground))
                                                .child(label),
                                        ),
                                )
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(rgb(palette.accent))
                                            .text_color(rgb(palette.background))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(icons::icon_glyph(
                                                icons::CHECK,
                                                rgb(palette.background),
                                            ))
                                            .child(t.active_label()),
                                    )
                                })
                        },
                    )),
            )
            .into_any_element()
    }

    fn render_settings_tabs_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let t = self.l10n();
        let draft = &self.settings_draft;
        let (enabled_tabs, disabled_tabs) = self.settings_tab_lists();
        let enabled_count = enabled_tabs.len();

        let surf = self.surface_alpha();
        let hover_bg = hex_alpha(palette.selection_bg, 0.45);
        let pos = draft.ui.position.to_ascii_lowercase();
        let pos_options = vec![
            (
                t.pick("Caret", "カーソル", "光标", "커서"),
                pos != "mouse" && pos != "center",
            ),
            (t.pick("Mouse", "マウス", "鼠标", "마우스"), pos == "mouse"),
            (t.pick("Center", "中央", "居中", "중앙"), pos == "center"),
        ];

        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "layout-position",
                t.pick("Popup position", "表示位置", "弹窗位置", "팝업 위치"),
                t.pick(
                    "Follow the caret or mouse when the popup fits. Otherwise, center it on screen.",
                    "画面内に収まるときだけカーソルやマウスに追従し、はみ出す場合は中央に表示します。",
                    "有足够空间时跟随光标或鼠标，否则居中显示。",
                    "공간이 충분할 때만 커서나 마우스를 따라갑니다. 화면을 벗어나면 중앙에 표시합니다.",
                ),
                SettingValue::Segmented {
                    options: pos_options,
                    on_pick: |this, oi| {
                        this.settings_draft.ui.position =
                            ["cursor", "mouse", "center"][oi.min(2)].to_string();
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                1,
                "layout-compact",
                t.pick(
                    "Compact Mode (Single-Pane List)",
                    "コンパクト表示（1ペイン一覧）",
                    "紧凑模式（单栏列表）",
                    "컴팩트 모드 (단일 목록)",
                ),
                t.pick(
                    "Hide the right preview pane by default for a tighter list view (toggle anytime with Ctrl+/).",
                    "既定で右側のプレビュー欄を隠し、一覧をすっきり表示します（Ctrl+/ でいつでも切り替えられます）。",
                    "默认隐藏右侧预览栏以获得更紧凑的列表（随时可按 Ctrl+/ 切换）。",
                    "기본으로 오른쪽 미리보기를 숨겨 목록을 간결하게 표시합니다(Ctrl+/ 로 언제든 전환 가능).",
                ),
                SettingValue::Toggle(draft.ui.compact_mode),
                cx,
            ))
            .child(self.setting_card(
                2,
                "layout-pins-first",
                t.pick(
                    "Show pinned clips first",
                    "ピン留めを先頭に表示",
                    "置顶内容优先显示",
                    "고정 항목 먼저 표시",
                ),
                t.pick(
                    "With no search, put pins above recent clips. Turn off to sort by last use.",
                    "未検索時にピン留めを先頭にまとめます。オフにすると最後に使った順に並びます。",
                    "未搜索时将置顶内容排在最近使用的内容前。关闭后按最后使用时间排序。",
                    "검색하지 않을 때 고정 항목을 먼저 표시합니다. 끄면 최근 사용순으로 정렬합니다.",
                ),
                SettingValue::Toggle(draft.ui.pins_first),
                cx,
            ))
            .children(enabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                let focus_idx = 3 + idx;
                let focused = self.settings_focus_idx == focus_idx;
                let tab_for_toggle = tab_id.clone();
                let tab_for_up = tab_id.clone();
                let tab_for_down = tab_id.clone();
                let can_up = idx > 0;
                let can_down = idx + 1 < enabled_count;
                let can_hide = enabled_count > 1;
                let row = div()
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if focused { hover_bg } else { surf })
                    .border_1()
                    .border_color(if focused {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        div()
                            .id(("tab-toggle-on", idx))
                            .h_flex()
                            .items_center()
                            .gap_2p5()
                            .flex_1()
                            .min_w_0()
                            .when(can_hide, |el| el.cursor_pointer().active(|s| s.opacity(0.8)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.settings_focus_idx = focus_idx;
                                if this.settings_draft.ui.tabs.len() > 1 {
                                    this.settings_draft
                                        .ui
                                        .tabs
                                        .retain(|t| !t.eq_ignore_ascii_case(&tab_for_toggle));
                                    this.settings_status = None;
                                }
                                let focus = this.settings_focus.clone();
                                window.focus(&focus, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.accent))
                                    .text_color(rgb(palette.background))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("ON"),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .child(icons::icon_glyph(
                                                icons::category_icon_by_id(tab_id),
                                                rgb(palette.accent),
                                            ))
                                            .child(t.tab_label(tab_id)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(t.tab_description(tab_id)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .id(("tab-up", idx))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(if can_up {
                                        rgb(palette.foreground)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .when(!can_up, |el| el.opacity(0.45))
                                    .text_xs()
                                    .when(can_up, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.75))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .settings_draft
                                                    .ui
                                                    .tabs
                                                    .iter()
                                                    .position(|t| {
                                                        t.eq_ignore_ascii_case(&tab_for_up)
                                                    })
                                                    && pos > 0
                                                {
                                                    this.settings_draft
                                                        .ui
                                                        .tabs
                                                        .swap(pos, pos - 1);
                                                    this.settings_focus_idx =
                                                        focus_idx.saturating_sub(1);
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            }))
                                    })
                                    .child(icons::CHEVRON_UP),
                            )
                            .child(
                                div()
                                    .id(("tab-down", idx))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(rgb(palette.border))
                                    .text_color(if can_down {
                                        rgb(palette.foreground)
                                    } else {
                                        rgb(palette.muted)
                                    })
                                    .when(!can_down, |el| el.opacity(0.45))
                                    .text_xs()
                                    .when(can_down, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.75))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .settings_draft
                                                    .ui
                                                    .tabs
                                                    .iter()
                                                    .position(|t| {
                                                        t.eq_ignore_ascii_case(&tab_for_down)
                                                    })
                                                    && pos + 1 < this.settings_draft.ui.tabs.len()
                                                {
                                                    this.settings_draft
                                                        .ui
                                                        .tabs
                                                        .swap(pos, pos + 1);
                                                    this.settings_focus_idx = focus_idx + 1;
                                                    this.settings_status = None;
                                                    cx.notify();
                                                }
                                            }))
                                    })
                                    .child(icons::CHEVRON_DOWN),
                            ),
                    );
                if idx == 0 {
                    div()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .pt_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.muted))
                                .child(t.pick(
                                    "Visible tabs · Click or Space to hide, ← / → or arrows to reorder",
                                    "表示するタブ · クリック／Space で非表示、← / → または矢印ボタンで並べ替え",
                                    "可见标签页 · 点击或按 Space 隐藏，← / → 或箭头调整顺序",
                                    "표시할 탭 · 클릭/Space로 숨기기, ← / → 또는 화살표로 순서 변경",
                                )),
                        )
                        .child(row)
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }))
            .children(disabled_tabs.iter().enumerate().map(|(idx, tab_id)| {
                let focus_idx = 3 + enabled_count + idx;
                let focused = self.settings_focus_idx == focus_idx;
                let tab_for_enable = tab_id.clone();
                let row = div()
                    .id(("tab-toggle-off", idx))
                    .flex_shrink_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if focused { hover_bg } else { surf })
                    .border_1()
                    .border_color(if focused {
                        rgb(palette.accent)
                    } else {
                        rgb(palette.border)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| s.opacity(0.85))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_focus_idx = focus_idx;
                        this.settings_draft.ui.tabs.push(tab_for_enable.clone());
                        this.settings_status = None;
                        let focus = this.settings_focus.clone();
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(self.inner_alpha())
                            .text_color(rgb(palette.muted))
                            .text_xs()
                            .child("OFF"),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .text_color(rgb(palette.muted))
                                    .child(icons::icon_glyph(
                                        icons::category_icon_by_id(tab_id),
                                        rgb(palette.muted),
                                    ))
                                    .child(t.tab_label(tab_id)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(t.tab_description(tab_id)),
                            ),
                    );
                if idx == 0 {
                    div()
                        .flex_shrink_0()
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .pt_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.muted))
                                .child(t.pick(
                                    "Hidden tabs · Click or Space to show",
                                    "非表示のタブ · クリック／Space で表示",
                                    "隐藏的标签页 · 点击或按 Space 显示",
                                    "숨긴 탭 · 클릭/Space로 표시",
                                )),
                        )
                        .child(row)
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }))
            .into_any_element()
    }

    fn render_settings_features_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "feat-romaji",
                t.pick(
                    "CJK Romanized Search (JP / ZH / KO)",
                    "日本語・中国語・韓国語の読み・ローマ字検索",
                    "中日韩拼音与罗马字搜索 (JP / ZH / KO)",
                    "한중일 로마자·발음 검색 (JP / ZH / KO)",
                ),
                t.pick(
                    "Match Japanese Romaji & Yomigana (kensaku / ほぞん), Chinese Zhuyin & Pinyin (ㄓㄨㄥ / zhongwen / zw), and Korean romanization & keys (hangugeo / gksrnr).",
                    "日本語のローマ字と読み（kensaku / ほぞん）、中国語の注音とピンイン（ㄓㄨㄥ / zhongwen / zw）、韓国語のローマ字とキー入力（hangugeo / gksrnr）で検索できます。",
                    "支持日语罗马字与假名读音（kensaku / ほぞん）、中文注音与拼音（ㄓㄨㄥ / zhongwen / zw）以及韩语罗马字与键位（hangugeo / gksrnr）。",
                    "일본어 로마자·읽기(kensaku / ほぞん), 중국어 주음·병음(ㄓㄨㄥ / zhongwen / zw), 한국어 로마자·두벌식 키 입력(hangugeo / gksrnr)으로 검색합니다.",
                ),
                SettingValue::Toggle(draft.features.romaji_search),
                cx,
            ))
            .child(self.setting_card(
                1,
                "feat-autopaste",
                t.pick(
                    "Smart Auto-Paste",
                    "自動貼り付け",
                    "智能自动粘贴",
                    "스마트 자동 붙여넣기",
                ),
                t.pick(
                    "Automatically paste into the previously focused window (Ctrl+Shift+V for terminals, Ctrl+V for GUI apps, Cmd+V on macOS).",
                    "直前に開いていたウィンドウへ自動で貼り付けます（端末は Ctrl+Shift+V、GUI アプリは Ctrl+V、macOS は Cmd+V）。",
                    "自动粘贴到之前所在的窗口（终端用 Ctrl+Shift+V，图形应用用 Ctrl+V，macOS 用 Cmd+V）。",
                    "직전에 사용하던 창에 자동으로 붙여넣습니다(터미널은 Ctrl+Shift+V, GUI 앱은 Ctrl+V, macOS는 Cmd+V).",
                ),
                SettingValue::Toggle(draft.features.auto_paste),
                cx,
            ))
            .child(self.setting_card(
                2,
                "feat-shell",
                t.pick(
                    "Shell History Integration",
                    "シェル履歴の連携",
                    "终端历史记录集成",
                    "셸 기록 연동",
                ),
                t.pick(
                    "Index recent commands from ~/.bash_history, ~/.zsh_history, and fish_history.",
                    "~/.bash_history、~/.zsh_history、fish_history から最近のコマンドを読み込みます。",
                    "从 ~/.bash_history、~/.zsh_history 和 fish_history 索引最近执行过的命令。",
                    "~/.bash_history, ~/.zsh_history, fish_history에서 최근 명령어를 불러옵니다.",
                ),
                SettingValue::Toggle(draft.features.shell_history),
                cx,
            ))
            .child(self.setting_card(
                3,
                "feat-files",
                t.pick(
                    "Recent Files Browser",
                    "最近のファイル一覧",
                    "最近文件浏览",
                    "최근 파일 탐색",
                ),
                t.pick(
                    "Show recently modified files from Downloads, Desktop, and Pictures.",
                    "Downloads・Desktop・Pictures で最近更新されたファイルを表示します。",
                    "显示 Downloads、Desktop 和 Pictures 中最近修改的文件。",
                    "Downloads, Desktop, Pictures에서 최근 수정된 파일을 표시합니다.",
                ),
                SettingValue::Toggle(draft.features.recent_files),
                cx,
            ))
            .child(self.setting_card(
                4,
                "feat-color",
                t.pick(
                    "Screen Color Picker",
                    "画面カラーピッカー",
                    "屏幕取色器",
                    "화면 색상 추출기",
                ),
                t.pick(
                    "Sample screen colors and convert between HEX, RGB, HSL, and OKLCH.",
                    "画面の色を取得し、HEX・RGB・HSL・OKLCH の形式に変換して貼れます。",
                    "拾取屏幕颜色并在 HEX、RGB、HSL 和 OKLCH 之间转换。",
                    "화면의 색상을 추출해 HEX, RGB, HSL, OKLCH 형식으로 변환합니다.",
                ),
                SettingValue::Toggle(draft.features.color_picker),
                cx,
            ))
            .child(self.setting_card(
                5,
                "feat-imgedit",
                t.pick(
                    "Inline Image Editor",
                    "アプリ内画像エディター",
                    "内置图片编辑器",
                    "내장 이미지 편집기",
                ),
                t.pick(
                    "Crop, highlight, mosaic-redact, arrow, text, and resize copied images directly inside kopipe (Ctrl+E).",
                    "コピーした画像を kopipe の中で切り抜き・ハイライト・モザイク・矢印・文字・サイズ変更できます（Ctrl+E）。",
                    "在 kopipe 内直接裁剪、高亮、打码、画箭头、标注并调整图片尺寸（Ctrl+E）。",
                    "복사한 이미지를 kopipe 안에서 바로 자르기, 강조, 모자이크, 화살표, 텍스트, 크기 조절할 수 있습니다(Ctrl+E).",
                ),
                SettingValue::Toggle(draft.features.image_editor),
                cx,
            ))
            .child(self.setting_card(
                6,
                "feat-links",
                t.pick(
                    "Look Up Copied Links",
                    "リンク先の情報を自動で取得",
                    "自动获取链接信息",
                    "링크 정보 자동으로 가져오기",
                ),
                t.pick(
                    "Read the title, description, and picture of a copied link for the list and search. Local addresses and links for signing in or unsubscribing stay unopened.",
                    "コピーしたリンクのタイトル・説明・画像を取得し、一覧と検索に使います。社内や自宅のアドレスと、ログインや配信停止などのリンクは開きません。",
                    "获取所复制链接的标题、说明和图片，用于列表和搜索。不会打开本地地址以及登录、退订等链接。",
                    "복사한 링크의 제목, 설명, 이미지를 가져와 목록과 검색에 사용합니다. 내부 주소와 로그인·수신 거부 링크는 열지 않습니다.",
                ),
                SettingValue::Toggle(draft.features.link_prefetch),
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_privacy_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        let pw_options = vec![
            (
                t.pick("Skip", "記録しない", "跳过", "건너뛰기"),
                draft.privacy.password_manager_policy == PasswordManagerPolicy::Skip,
            ),
            (
                t.pick("Quarantine", "隔離", "隔离", "격리"),
                draft.privacy.password_manager_policy == PasswordManagerPolicy::Quarantine,
            ),
        ];
        let ttl = draft.privacy.secret_ttl_hours;
        let ttl_options = vec![
            ("1h", ttl == 1),
            ("6h", ttl == 6),
            ("24h", ttl == 24),
            ("7d", ttl == 168),
            (t.pick("Never", "なし", "永不", "없음"), ttl == 0),
        ];
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "priv-secret-detect",
                t.pick(
                    "Auto-Quarantine Secrets (API Keys & Tokens)",
                    "API キー・トークンの自動隔離",
                    "自动隔离密钥（API 密钥与令牌）",
                    "시크릿 자동 격리 (API 키 및 토큰)",
                ),
                t.pick(
                    "Detect sk-, ghp_, AKIA, JWT, PEM private keys, and env secrets and isolate them in the Keyring tab.",
                    "sk-・ghp_・AKIA・JWT・PEM 秘密鍵・環境変数の機密値を検出し、シークレットタブへ分けて保管します。",
                    "检测 sk-、ghp_、AKIA、JWT、PEM 私钥和环境变量密钥，并隔离到密钥标签页。",
                    "sk-, ghp_, AKIA, JWT, PEM 개인 키와 환경 변수 시크릿을 감지해 시크릿 탭에 격리합니다.",
                ),
                SettingValue::Toggle(draft.privacy.secret_detection),
                cx,
            ))
            .child(self.setting_card(
                1,
                "priv-pw-mgr",
                t.pick(
                    "Password Manager Copies (1Password, Bitwarden, KeePassXC)",
                    "パスワード管理アプリからのコピー（1Password・Bitwarden・KeePassXC）",
                    "密码管理器复制内容（1Password、Bitwarden、KeePassXC）",
                    "비밀번호 관리자 복사 항목 (1Password, Bitwarden, KeePassXC)",
                ),
                t.pick(
                    "Choose whether copies from password managers are ignored completely or isolated in the Secrets Vault.",
                    "パスワード管理アプリからコピーした内容を記録しないか、シークレットへ隔離するかを選びます。",
                    "选择将来自密码管理器的复制内容完全忽略，还是隔离保存到密钥保险库。",
                    "비밀번호 관리자에서 복사한 내용을 완전히 무시할지, 시크릿에 격리할지 선택합니다.",
                ),
                SettingValue::Segmented {
                    options: pw_options,
                    on_pick: |this, oi| {
                        this.settings_draft.privacy.password_manager_policy = if oi == 0 {
                            PasswordManagerPolicy::Skip
                        } else {
                            PasswordManagerPolicy::Quarantine
                        };
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                2,
                "priv-secret-ttl",
                t.pick(
                    "Secret Auto-Expiration TTL",
                    "シークレットの有効期限",
                    "密钥自动过期时间",
                    "시크릿 자동 만료 시간",
                ),
                t.pick(
                    "Unpinned secrets are automatically deleted after this duration. Pinned secrets never expire.",
                    "ピン留めしていないシークレットは、この時間が過ぎると自動で削除されます。ピン留めした項目は期限切れになりません。",
                    "未置顶的密钥会在达到此时长后自动删除；已置顶的密钥永不过期。",
                    "고정하지 않은 시크릿은 이 시간이 지나면 자동으로 삭제됩니다. 고정한 항목은 만료되지 않습니다.",
                ),
                SettingValue::Segmented {
                    options: ttl_options,
                    on_pick: |this, oi| {
                        this.settings_draft.privacy.secret_ttl_hours =
                            [1, 6, 24, 168, 0][oi.min(4)];
                    },
                },
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_agent_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let t = self.l10n();
        let pol = draft.mcp.secret_access_policy;
        let policy_options = vec![
            (
                t.pick("Ask", "毎回確認", "每次询问", "매번 묻기"),
                pol == SecretAccessPolicy::Ask,
            ),
            (
                t.pick("Session", "セッション許可", "本次会话", "세션 허용"),
                pol == SecretAccessPolicy::AllowSession,
            ),
            (
                t.pick("Deny", "常に拒否", "始终拒绝", "항상 거부"),
                pol == SecretAccessPolicy::Deny,
            ),
        ];
        let setup_commands: [(&'static str, &'static str); 4] = [
            (
                t.pick(
                    "CLI + Skill (zero token overhead)",
                    "CLI + Skill（トークン消費なし）",
                    "CLI + Skill（无额外令牌开销）",
                    "CLI + Skill (토큰 오버헤드 없음)",
                ),
                "npx skills add Kairi/kopipe",
            ),
            (
                t.pick(
                    "MCP for shared bundles",
                    "共有バンドル専用 MCP",
                    "仅共享上下文包的 MCP",
                    "공유 번들 전용 MCP",
                ),
                "kopipe mcp --bundle-only install --target all",
            ),
            (
                t.pick(
                    "Tailscale remote MCP client JSON",
                    "Tailscale リモート MCP 設定 JSON",
                    "Tailscale 远程 MCP 客户端 JSON",
                    "Tailscale 원격 MCP 클라이언트 JSON",
                ),
                "kopipe mcp print-config --tailscale",
            ),
            (
                t.pick("Audit log", "監査ログ", "审计日志", "감사 로그"),
                "kopipe secret audit",
            ),
        ];
        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "mcp-secret-policy",
                t.pick(
                    "Agent Secret Access Permission",
                    "エージェントのシークレット利用許可",
                    "AI 助手密钥访问权限",
                    "에이전트 시크릿 접근 권한",
                ),
                t.pick(
                    "Controls what happens when an AI agent requests a secret via `secret_get` or `kopipe secret exec`. All attempts are audit-logged.",
                    "AI エージェントが `secret_get` や `kopipe secret exec` でシークレットを要求したときの動作を選びます。要求はすべて監査ログに記録されます。",
                    "控制 AI 助手通过 `secret_get` 或 `kopipe secret exec` 请求密钥时的处理方式。所有请求都会记录到审计日志。",
                    "AI 에이전트가 `secret_get` 또는 `kopipe secret exec`로 시크릿을 요청할 때의 동작을 설정합니다. 모든 시도는 감사 로그에 기록됩니다.",
                ),
                SettingValue::Segmented {
                    options: policy_options,
                    on_pick: |this, oi| {
                        this.settings_draft.mcp.secret_access_policy = [
                            SecretAccessPolicy::Ask,
                            SecretAccessPolicy::AllowSession,
                            SecretAccessPolicy::Deny,
                        ][oi.min(2)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                1,
                "mcp-readonly",
                t.pick(
                    "MCP Default Read-Only Mode",
                    "MCP の既定を読み取り専用にする",
                    "MCP 默认只读模式",
                    "MCP 기본 읽기 전용 모드",
                ),
                t.pick(
                    "Disable write tools (clipboard_write, snippet_save, snippet_delete, clipboard_pin) when running `kopipe mcp`.",
                    "`kopipe mcp` の実行時に書き込みツール（clipboard_write・snippet_save・snippet_delete・clipboard_pin）を無効にします。",
                    "运行 `kopipe mcp` 时禁用写入工具（clipboard_write、snippet_save、snippet_delete、clipboard_pin）。",
                    "`kopipe mcp` 실행 시 쓰기 도구(clipboard_write, snippet_save, snippet_delete, clipboard_pin)를 비활성화합니다.",
                ),
                SettingValue::Toggle(draft.mcp.default_read_only),
                cx,
            ))
            .child(self.setting_card(
                2,
                "agent-cap-enabled",
                t.pick(
                    "Auto-Capture Agent Prompts & Responses",
                    "エージェントのプロンプトと応答を自動記録",
                    "自动记录 AI 助手提示词与回复",
                    "에이전트 프롬프트 및 응답 자동 기록",
                ),
                t.pick(
                    "Automatically record prompts and AI agent replies into kopipe history via `kopipe hook`.",
                    "`kopipe hook` 経由でプロンプトと AI エージェントの応答を kopipe の履歴へ自動で記録します。",
                    "通过 `kopipe hook` 自动将提示词和 AI 助手回复记录到 kopipe 历史。",
                    "`kopipe hook`를 통해 프롬프트와 AI 에이전트 응답을 kopipe 기록에 자동으로 저장합니다.",
                ),
                SettingValue::Toggle(draft.agent_capture.enabled),
                cx,
            ))
            .child(self.setting_card(
                3,
                "agent-cap-copy-resp",
                t.pick(
                    "Auto-Copy Agent Responses to Clipboard",
                    "エージェントの応答をクリップボードへ自動コピー",
                    "自动将 AI 助手回复复制到剪贴板",
                    "에이전트 응답을 클립보드에 자동 복사",
                ),
                t.pick(
                    "Copy the agent's latest reply directly to the live OS clipboard so you can paste it immediately.",
                    "エージェントの最新の応答を OS のクリップボードへ自動でコピーし、すぐ貼り付けられるようにします。",
                    "将 AI 助手的最新回复直接复制到系统剪贴板，方便立即粘贴。",
                    "에이전트의 최신 응답을 바로 붙여넣을 수 있도록 OS 클립보드에 자동으로 복사합니다.",
                ),
                SettingValue::Toggle(draft.agent_capture.copy_response_to_clipboard),
                cx,
            ))
            .child(self.setting_card(
                4,
                "agent-cap-copy-prompt",
                t.pick(
                    "Auto-Copy Prompts to Clipboard",
                    "プロンプトをクリップボードへ自動コピー",
                    "自动将提示词复制到剪贴板",
                    "프롬프트를 클립보드에 자동 복사",
                ),
                t.pick(
                    "Also copy your submitted prompts to the live OS clipboard (when off, prompts are still saved in kopipe history).",
                    "送信したプロンプトも OS のクリップボードへコピーします（オフでも kopipe の履歴には保存されます）。",
                    "也将提交的提示词复制到系统剪贴板（关闭时仍会保存在 kopipe 历史中）。",
                    "입력한 프롬프트도 OS 클립보드에 복사합니다(꺼도 kopipe 기록에는 저장됩니다).",
                ),
                SettingValue::Toggle(draft.agent_capture.copy_prompt_to_clipboard),
                cx,
            ))
            .child(self.setting_card(
                5,
                "mcp-ts-enabled",
                t.pick(
                    "Tailscale HTTP MCP Server",
                    "Tailscale HTTP MCP サーバー",
                    "Tailscale HTTP MCP 服务器",
                    "Tailscale HTTP MCP 서버",
                ),
                t.pick(
                    "Serve Streamable HTTP MCP over your Tailscale IP while daemon runs. Secret Vault tools are unconditionally disabled.",
                    "daemon 実行中に Tailscale IP 上で Streamable HTTP MCP を公開します。シークレットツールは常に無効です。",
                    "daemon 运行时在 Tailscale IP 上提供 Streamable HTTP MCP。密钥库工具始终禁用。",
                    "데몬 실행 중 Tailscale IP에서 Streamable HTTP MCP를 제공합니다. 시크릿 도구는 항상 비활성화됩니다.",
                ),
                SettingValue::Toggle(draft.mcp.tailscale_enabled),
                cx,
            ))
            .child(self.setting_card(
                6,
                "mcp-ts-readonly",
                t.pick(
                    "Tailscale MCP Read-Only Mode",
                    "Tailscale MCP を読み取り専用にする",
                    "Tailscale MCP 只读模式",
                    "Tailscale MCP 읽기 전용 모드",
                ),
                t.pick(
                    "Disable clipboard and snippet write tools for remote Tailscale MCP clients.",
                    "リモートの Tailscale MCP クライアントからの書き込みツールを無効にします。",
                    "对远程 Tailscale MCP 客户端禁用剪贴板和片段写入工具。",
                    "원격 Tailscale MCP 클라이언트의 클립보드 및 스니펫 쓰기 도구를 비활성화합니다.",
                ),
                SettingValue::Toggle(draft.mcp.tailscale_read_only),
                cx,
            ))
            .child(self.setting_card(
                7,
                "mcp-ts-bundle-only",
                t.pick(
                    "Tailscale MCP Bundle-Only Mode",
                    "Tailscale MCP を共有バンドル専用にする",
                    "Tailscale MCP 仅限共享包模式",
                    "Tailscale MCP 공유 번들 전용 모드",
                ),
                t.pick(
                    "Restrict remote Tailscale MCP to `clipboard_get_bundle` with explicit share IDs only.",
                    "リモート Tailscale MCP を共有 ID 指定の `clipboard_get_bundle` のみに制限します。",
                    "将远程 Tailscale MCP 限制为仅允许凭共享 ID 调用 `clipboard_get_bundle`。",
                    "원격 Tailscale MCP를 공유 ID 기반 `clipboard_get_bundle` 전용으로 제한합니다.",
                ),
                SettingValue::Toggle(draft.mcp.tailscale_bundle_only),
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(surf)
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.accent))
                            .child(icons::icon_glyph(icons::ROBOT, rgb(palette.accent)))
                            .child(t.pick(
                                "CONNECTING AI CODING AGENTS",
                                "AI コーディングエージェントとの連携",
                                "连接 AI 编程助手",
                                "AI 코딩 에이전트 연결",
                            )),
                    )
                    .children(setup_commands.into_iter().enumerate().map(|(ci, (label, cmd))| {
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(self.inner_alpha())
                            .border_1()
                            .border_color(hex_alpha(palette.border, 0.6))
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .truncate()
                                            .child(cmd),
                                    ),
                            )
                            .child(
                                chrome::button(
                                    match ci {
                                        0 => "agent-cmd-copy-0",
                                        1 => "agent-cmd-copy-1",
                                        2 => "agent-cmd-copy-2",
                                        _ => "agent-cmd-copy-3",
                                    },
                                    icons::COPY,
                                    t.copy_btn(),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let write = backend::paste_text(
                                        cmd.to_string(),
                                        PasteStrategy::CopyOnly,
                                        None,
                                    );
                                    let msg = this.l10n().pick(
                                        "Command copied",
                                        "コマンドをコピーしました",
                                        "已复制命令",
                                        "명령어를 복사했습니다",
                                    );
                                    this.show_copy_result(write, msg, cx);
                                })),
                            )
                    })),
            )
            .into_any_element()
    }

    fn render_settings_history_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.settings_draft;
        let t = self.l10n();
        let action_options = vec![
            (
                t.pick("Paste", "貼り付け", "粘贴", "붙여넣기"),
                draft.paste.default_action == DefaultPasteAction::Paste,
            ),
            (
                t.pick("Copy only", "コピーのみ", "仅复制", "복사만"),
                draft.paste.default_action == DefaultPasteAction::CopyOnly,
            ),
        ];
        let max_items = draft.history.max_history_items;
        let max_options = vec![
            ("500", max_items == 500),
            ("1000", max_items == 1000),
            ("2500", max_items == 2500),
            ("5000", max_items == 5000),
        ];
        let retention = draft.history.retention_days;
        let retention_options = vec![
            (t.pick("7d", "7日", "7天", "7일"), retention == 7),
            (t.pick("30d", "30日", "30天", "30일"), retention == 30),
            (t.pick("90d", "90日", "90天", "90일"), retention == 90),
            (t.pick("365d", "365日", "365天", "365일"), retention == 365),
        ];
        let export_dirs = ["~/Downloads", "~/Desktop", "~/Documents", "~/Pictures"];
        let export_value = if export_dirs.contains(&draft.ui.export_dir.as_str()) {
            let cur = draft.ui.export_dir.as_str();
            SettingValue::Segmented {
                options: vec![
                    ("Downloads", cur == "~/Downloads"),
                    ("Desktop", cur == "~/Desktop"),
                    ("Docs", cur == "~/Documents"),
                    ("Pics", cur == "~/Pictures"),
                ],
                on_pick: |this, oi| {
                    this.settings_draft.ui.export_dir =
                        ["~/Downloads", "~/Desktop", "~/Documents", "~/Pictures"][oi.min(3)]
                            .to_string();
                },
            }
        } else {
            SettingValue::Choice(draft.ui.export_dir.clone())
        };

        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "paste-default-action",
                t.pick(
                    "Default Enter Key Action",
                    "Enter キーの既定動作",
                    "Enter 键默认行为",
                    "Enter 키 기본 동작",
                ),
                t.pick(
                    "Choose whether pressing Enter immediately pastes into your previous app or only copies to clipboard.",
                    "Enter を押したとき直前のアプリへすぐ貼り付けるか、クリップボードにコピーするだけにするかを選びます。",
                    "选择按 Enter 时是立即粘贴到之前的应用程序，还是仅复制到剪贴板。",
                    "Enter를 눌렀을 때 이전 앱에 바로 붙여넣을지, 클립보드에 복사만 할지 선택합니다.",
                ),
                SettingValue::Segmented {
                    options: action_options,
                    on_pick: |this, oi| {
                        this.settings_draft.paste.default_action = if oi == 0 {
                            DefaultPasteAction::Paste
                        } else {
                            DefaultPasteAction::CopyOnly
                        };
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                1,
                "hist-max-items",
                t.pick(
                    "Maximum History Items",
                    "履歴の最大保存件数",
                    "最大历史记录数",
                    "최대 기록 수",
                ),
                t.pick(
                    "Move older unpinned clips to Bin. This limit does not affect notes in Later.",
                    "上限を超えた、ピン留めしていない履歴をゴミ箱へ移します。「後で貼る」の文章は対象外です。",
                    "将超出上限的未置顶记录移至回收站。不影响「稍后粘贴」中的内容。",
                    "한도를 넘은 미고정 기록을 휴지통으로 옮깁니다. '나중에' 탭의 글에는 적용되지 않습니다.",
                ),
                SettingValue::Segmented {
                    options: max_options,
                    on_pick: |this, oi| {
                        this.settings_draft.history.max_history_items =
                            [500, 1000, 2500, 5000][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                2,
                "hist-retention",
                t.pick(
                    "History Retention Period",
                    "履歴の保持期間",
                    "历史保留期限",
                    "기록 보관 기간",
                ),
                t.pick(
                    "Move unpinned clips to Bin after this many days of inactivity. Notes in Later are kept.",
                    "ピン留めせず、指定した日数使わなかった履歴をゴミ箱へ移します。「後で貼る」の文章は残ります。",
                    "在指定天数未使用后，将未置顶记录移至回收站。「稍后粘贴」中的内容会保留。",
                    "지정한 일수 동안 사용하지 않은 미고정 기록을 휴지통으로 옮깁니다. '나중에' 탭의 글은 유지됩니다.",
                ),
                SettingValue::Segmented {
                    options: retention_options,
                    on_pick: |this, oi| {
                        this.settings_draft.history.retention_days =
                            [7, 30, 90, 365][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                3,
                "hist-export-dir",
                t.pick(
                    "Default File Export Folder",
                    "ファイル保存先の既定フォルダー",
                    "默认文件导出文件夹",
                    "기본 파일 저장 폴더",
                ),
                t.pick(
                    "Where Save to File (Ctrl+Shift+S) and kopipe export write files (custom path via: kopipe config set ui.export_dir <path>).",
                    "ファイル保存（Ctrl+Shift+S）や kopipe export の出力先です（任意のパスは kopipe config set ui.export_dir <path> で指定できます）。",
                    "保存为文件（Ctrl+Shift+S）与 kopipe export 的输出目录（自定义路径请运行 kopipe config set ui.export_dir <path>）。",
                    "파일 저장(Ctrl+Shift+S)과 kopipe export의 저장 경로입니다(사용자 지정 경로: kopipe config set ui.export_dir <path>).",
                ),
                export_value,
                cx,
            ))
            .into_any_element()
    }

    fn render_settings_sync_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let draft = &self.settings_draft;
        let sync = &draft.sync;
        let t = self.l10n();

        let role_options = vec![
            (
                t.pick("Client", "クライアント", "客户端", "클라이언트"),
                sync.role == SyncRole::Client,
            ),
            (
                t.pick("Hub", "ハブ", "中心 Hub", "허브"),
                sync.role == SyncRole::Hub,
            ),
        ];
        let interval = sync.interval_secs;
        let interval_options = vec![
            ("5s", interval == 5),
            ("15s", interval == 15),
            ("30s", interval == 30),
            ("60s", interval == 60),
        ];
        let ret = sync.event_retention_days;
        let ret_options = vec![
            (t.pick("7d", "7日", "7天", "7일"), ret == 7),
            (t.pick("30d", "30日", "30天", "30일"), ret == 30),
            (t.pick("90d", "90日", "90天", "90일"), ret == 90),
            (t.off_label(), ret == 0),
        ];
        let max_ev = sync.max_sync_events;
        let max_ev_options = vec![
            ("2000", max_ev == 2_000),
            ("10000", max_ev == 10_000),
            ("50000", max_ev == 50_000),
            (t.off_label(), max_ev == 0),
        ];

        let endpoint_summary = match sync.role {
            SyncRole::Client => {
                let hub_label = if sync.hub.trim().is_empty() {
                    t.pick("(hub not set)", "（ハブ未設定）", "（未设置 Hub）", "(허브 미설정)")
                } else {
                    sync.hub.as_str()
                };
                format!("hub={hub_label} · port={}", sync.port)
            }
            SyncRole::Hub => format!("bind={}:{}", sync.bind, sync.port),
        };
        let auth_label = if sync.auth_token.trim().is_empty() {
            t.pick("auth: tailnet ACL", "認証: Tailnet ACL", "认证: Tailnet ACL", "인증: Tailnet ACL")
        } else {
            t.pick("auth: Bearer token", "認証: Bearer トークン", "认证: Bearer 令牌", "인증: Bearer 토큰")
        };

        let sync_commands: [(&'static str, &'static str); 3] = [
            (
                t.pick(
                    "Set up this machine as Hub",
                    "このマシンを Hub に設定",
                    "将此设备设为 Hub",
                    "이 머신을 Hub로 설정",
                ),
                "kopipe sync init --hub",
            ),
            (
                t.pick(
                    "Connect as Client to a Hub",
                    "Client として Hub に接続",
                    "作为客户端连接到 Hub",
                    "클라이언트로 Hub에 연결",
                ),
                "kopipe sync init --client <hub-host>",
            ),
            (
                t.pick(
                    "Sync now (with backfill)",
                    "今すぐ同期（既存データ含む）",
                    "立即同步（含历史回填）",
                    "지금 동기화(기존 데이터 포함)",
                ),
                "kopipe sync now --backfill",
            ),
        ];

        self.settings_cards()
            .gap_2()
            .child(self.setting_card(
                0,
                "sync-enabled",
                t.pick(
                    "Tailscale Sync",
                    "Tailscale 同期",
                    "Tailscale 同步",
                    "Tailscale 동기화",
                ),
                t.pick(
                    "Enable offline-first multi-machine sync over Tailscale. Secrets in Keyring are never synced.",
                    "Tailscale 経由のオフライン対応マルチマシン同期を有効にします。シークレットは一切同期されません。",
                    "启用基于 Tailscale 的离线优先多机同步。密钥库中的密钥绝不会同步。",
                    "Tailscale 기반 오프라인 우선 멀티머신 동기화를 활성화합니다. 시크릿은 절대 동기화되지 않습니다.",
                ),
                SettingValue::Toggle(sync.enabled),
                cx,
            ))
            .child(self.setting_card(
                1,
                "sync-role",
                t.pick(
                    "Sync Machine Role",
                    "同期ロール（Client / Hub）",
                    "同步角色（Client / Hub）",
                    "동기화 역할 (Client / Hub)",
                ),
                t.pick(
                    "Designate one always-on machine as Hub and other machines as Clients.",
                    "常時起動の 1 台を Hub、その他のマシンを Client として構成します。",
                    "指定一台常在线设备为 Hub，其余设备作为客户端。",
                    "항상 켜져 있는 1대를 Hub로, 나머지 기기를 클라이언트로 구성합니다.",
                ),
                SettingValue::Segmented {
                    options: role_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.role = if oi == 0 {
                            SyncRole::Client
                        } else {
                            SyncRole::Hub
                        };
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                2,
                "sync-interval",
                t.pick("Sync Interval", "同期間隔", "同步间隔", "동기화 간격"),
                t.pick(
                    "How often a Sync Client pushes and pulls updates in the background.",
                    "Client モードでバックグラウンド同期を実行する間隔です。",
                    "客户端在后台推送和拉取更新的频率。",
                    "클라이언트가 백그라운드에서 업데이트를 주고받는 주기입니다.",
                ),
                SettingValue::Segmented {
                    options: interval_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.interval_secs = [5, 15, 30, 60][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                3,
                "sync-history",
                t.pick(
                    "Sync Clipboard History",
                    "クリップボード履歴を同期",
                    "同步剪贴板历史",
                    "클립보드 기록 동기화",
                ),
                t.pick(
                    "Sync non-secret clipboard items and Later notes across machines.",
                    "機密以外のコピー履歴と「後で貼る」メモをマシン間で同期します。",
                    "在多台设备间同步非敏感剪贴板历史和稍后粘贴笔记。",
                    "민감하지 않은 클립보드 기록과 나중에 붙여넣기 메모를 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_history),
                cx,
            ))
            .child(self.setting_card(
                4,
                "sync-snippets",
                t.pick(
                    "Sync Snippets & Folders",
                    "スニペットとフォルダーを同期",
                    "同步片段与文件夹",
                    "스니펫 및 폴더 동기화",
                ),
                t.pick(
                    "Keep reusable snippets and folder groups synchronized.",
                    "スニペットとフォルダー構成をマシン間で同期します。",
                    "保持常用片段和文件夹分组同步。",
                    "재사용 스니펫과 폴더 구성을 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_snippets),
                cx,
            ))
            .child(self.setting_card(
                5,
                "sync-bundles",
                t.pick(
                    "Sync Context Bundles",
                    "コンテキストバンドルを同期",
                    "同步上下文包",
                    "컨텍스트 번들 동기화",
                ),
                t.pick(
                    "Sync bundle drafts and shared snapshots across machines.",
                    "バンドルの下書きと共有スナップショットをマシン間で同期します。",
                    "在多台设备间同步上下文包草稿和共享快照。",
                    "번들 초안과 공유 스냅샷을 기기 간에 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_bundles),
                cx,
            ))
            .child(self.setting_card(
                6,
                "sync-shell",
                t.pick(
                    "Sync Shell History",
                    "シェル履歴を同期",
                    "同步终端历史",
                    "셸 기록 동기화",
                ),
                t.pick(
                    "Share non-secret shell commands recorded by kopipe shell hooks.",
                    "kopipe シェルフックで記録した機密以外のコマンド履歴を同期します。",
                    "同步由 kopipe 终端钩子记录的非敏感命令历史。",
                    "kopipe 셸 훅으로 기록된 비민감 명령어 기록을 동기화합니다.",
                ),
                SettingValue::Toggle(sync.sync_shell_history),
                cx,
            ))
            .child(self.setting_card(
                7,
                "sync-auto-copy",
                t.pick(
                    "Auto-Copy Remote Clips",
                    "他マシンの最新コピーを自動反映",
                    "自动复制远端最新剪贴项",
                    "원격 최신 클립 자동 복사",
                ),
                t.pick(
                    "Automatically place the newest remote copy onto your local OS clipboard.",
                    "他マシンから届いた最新コピーをローカルの OS クリップボードへ自動でセットします。",
                    "自动将最新同步的远端内容写入本地系统剪贴板。",
                    "다른 기기에서 동기화된 최신 복사 항목을 로컬 OS 클립보드에 자동 반영합니다.",
                ),
                SettingValue::Toggle(sync.auto_copy_remote),
                cx,
            ))
            .child(self.setting_card(
                8,
                "sync-retention",
                t.pick(
                    "Sync Event Log Retention",
                    "同期イベントログの保持期間",
                    "同步事件日志保留期限",
                    "동기화 이벤트 로그 보관 기간",
                ),
                t.pick(
                    "Automatically compact already-synced events older than this many days.",
                    "指定した日数より古い同期済みイベントログを自動でコンパクションします。",
                    "自动压缩早于此天数的已同步事件日志。",
                    "지정한 일수보다 오래된 동기화 완료 이벤트 로그를 자동으로 압축합니다.",
                ),
                SettingValue::Segmented {
                    options: ret_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.event_retention_days = [7, 30, 90, 0][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(self.setting_card(
                9,
                "sync-max-events",
                t.pick(
                    "Sync Event Log Max Events",
                    "同期イベントログの保持上限",
                    "同步事件日志最大条数",
                    "동기화 이벤트 로그 최대 건수",
                ),
                t.pick(
                    "Cap stored synced events before compacting the oldest entries (unsynced offline events are always kept).",
                    "同期済みイベントログの最大件数を制限します（未同期のオフラインイベントは常に保持されます）。",
                    "限制已同步事件日志的最大条数（未同步的离线事件始终保留）。",
                    "동기화된 이벤트 로그의 최대 건수를 제한합니다(미동기화 오프라인 이벤트는 항상 유지).",
                ),
                SettingValue::Segmented {
                    options: max_ev_options,
                    on_pick: |this, oi| {
                        this.settings_draft.sync.max_sync_events =
                            [2_000, 10_000, 50_000, 0][oi.min(3)];
                    },
                },
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(surf)
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.accent))
                                    .child(icons::icon_glyph(icons::SYNC, rgb(palette.accent)))
                                    .child(t.pick(
                                        "TAILSCALE SYNC SETUP",
                                        "TAILSCALE 同期セットアップ",
                                        "TAILSCALE 同步配置",
                                        "TAILSCALE 동기화 설정",
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .child(format!("{endpoint_summary} · {auth_label}")),
                            ),
                    )
                    .children(sync_commands.into_iter().enumerate().map(|(ci, (label, cmd))| {
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(self.inner_alpha())
                            .border_1()
                            .border_color(hex_alpha(palette.border, 0.6))
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(palette.muted))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.foreground))
                                            .truncate()
                                            .child(cmd),
                                    ),
                            )
                            .child(
                                chrome::button(
                                    match ci {
                                        0 => "sync-cmd-copy-0",
                                        1 => "sync-cmd-copy-1",
                                        _ => "sync-cmd-copy-2",
                                    },
                                    icons::COPY,
                                    t.copy_btn(),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let write = backend::paste_text(
                                        cmd.to_string(),
                                        PasteStrategy::CopyOnly,
                                        None,
                                    );
                                    let msg = this.l10n().pick(
                                        "Command copied",
                                        "コマンドをコピーしました",
                                        "已复制命令",
                                        "명령어를 복사했습니다",
                                    );
                                    this.show_copy_result(write, msg, cx);
                                })),
                            )
                    })),
            )
            .into_any_element()
    }
}
