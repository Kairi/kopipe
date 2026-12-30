use super::navigation::step_index;
use super::shortcuts::{DETAILS_CARD, FIRST_UI_KEYBIND, TOGGLE_CARD};
use super::tabs::FIRST_TAB;
use super::{
    APPEAR_FONT_SIZE, APPEAR_LANGUAGE, APPEAR_OPACITY, APPEAR_THEME, APPEAR_WINDOW_SIZE,
    SettingsSection,
};
use crate::{KopipeWindow, chrome, hex_alpha, highlight, icons, search_text};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_core::{KopipeMatcher, UiKeyAction};

pub(crate) struct SettingsSearchEntry {
    pub(crate) section: SettingsSection,
    pub(crate) item_idx: usize,
    pub(crate) title: &'static str,
    pub(crate) description: &'static str,
    keywords: &'static str,
}


impl KopipeWindow {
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
                section: SettingsSection::Keybindings,
                item_idx: TOGGLE_CARD,
                title: t.toggle_key_title(),
                description: t.shortcut_card_hint(),
                keywords: "shortcut key keybinding hotkey hyprland sway toggle open mini simple ショートカット キー 割り当て 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: DETAILS_CARD,
                title: t.toggle_details_key_title(),
                description: t.shortcut_card_hint(),
                keywords: "shortcut key keybinding hotkey hyprland sway toggle open full details ショートカット キー 割り当て 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::TabsAndLayout,
                item_idx: FIRST_TAB,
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
                section: SettingsSection::Features,
                item_idx: 7,
                title: t.rich_text_title(),
                description: t.rich_text_desc(),
                keywords: "rich text html markdown formatting paste 書式 富文本 서식",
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
                section: SettingsSection::PrivacyAndSecrets,
                item_idx: 3,
                title: t.pick(
                    "Vault Encryption Key Storage",
                    "Vault 暗号鍵の保管場所",
                    "密钥库主密钥存储方式",
                    "Vault 암호화 키 저장 위치",
                ),
                description: t.pick(
                    "Store Vault key in OS Keyring (Keychain / Credential Manager / Secret Service) or 0600 file",
                    "Vault 暗号鍵を OS キーリングまたは 0600 ファイルに保管",
                    "将密钥库主密钥保存在系统钥匙串或 0600 文件中",
                    "Vault 암호화 키를 OS 키링 또는 0600 파일에 저장",
                ),
                keywords: "vault key keyring keychain credential secret service file storage auto 暗号鍵 キーリング 钥匙串 키링",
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
                    "Encrypted Relay-Only Hub",
                    "暗号化リレー専用 Hub モード",
                    "加密纯中继 Hub 模式",
                    "암호화 릴레이 전용 Hub 모드",
                ),
                description: t.pick(
                    "Relay encrypted Sync v2 events and blobs without holding the Sync Key",
                    "Sync Key を持たずに暗号化済みイベントと画像のみを中継",
                    "不持有同步密钥，仅中继加密的 Sync v2 事件与图片",
                    "동기화 키 없이 암호화된 Sync v2 이벤트와 이미지만 중계",
                ),
                keywords: "sync relay only zero knowledge e2ee encrypted hub リレー ゼロ知識 暗号化 零知识 릴레이",
            },
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 3,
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
                item_idx: 4,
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
                item_idx: 5,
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
                item_idx: 6,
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
                item_idx: 7,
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
                item_idx: 8,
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
                item_idx: 9,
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
                item_idx: 10,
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
            SettingsSearchEntry {
                section: SettingsSection::Sync,
                item_idx: 11,
                title: t.pick(
                    "Relay Image Storage Limit",
                    "リレーの画像の合計容量",
                    "中继图片存储上限",
                    "릴레이 이미지 저장 한도",
                ),
                description: t.pick(
                    "Total size of the encrypted images a relay-only Hub keeps",
                    "リレー専用 Hub が保管する暗号化画像の合計サイズ",
                    "纯中继 Hub 保存的加密图片总大小",
                    "릴레이 전용 Hub가 보관하는 암호화 이미지의 총 크기",
                ),
                keywords: "sync relay image storage disk size limit cap リレー 画像 容量 上限 中继 용량",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND,
                title: t.keybinding_action_label(UiKeyAction::ToggleDetail),
                description: t.keybinding_action_desc(UiKeyAction::ToggleDetail),
                keywords: "keybinding shortcut space detail simple view キーバインド 詳細 シンプル 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 1,
                title: t.keybinding_action_label(UiKeyAction::SelectRow),
                description: t.keybinding_action_desc(UiKeyAction::SelectRow),
                keywords: "keybinding shortcut select multi pick ctrl+x キーバインド 選択 複数 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 2,
                title: t.keybinding_action_label(UiKeyAction::TogglePin),
                description: t.keybinding_action_desc(UiKeyAction::TogglePin),
                keywords: "keybinding shortcut pin favorite ctrl+s キーバインド ピン お気に入り 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 3,
                title: t.keybinding_action_label(UiKeyAction::DeleteSelected),
                description: t.keybinding_action_desc(UiKeyAction::DeleteSelected),
                keywords: "keybinding shortcut delete trash bin ctrl+d キーバインド 削除 ゴミ箱 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 4,
                title: t.keybinding_action_label(UiKeyAction::EditSelected),
                description: t.keybinding_action_desc(UiKeyAction::EditSelected),
                keywords: "keybinding shortcut edit inline ctrl+e キーバインド 編集 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 5,
                title: t.keybinding_action_label(UiKeyAction::OpenReader),
                description: t.keybinding_action_desc(UiKeyAction::OpenReader),
                keywords: "keybinding shortcut reader view ctrl+r キーバインド 閲覧 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 6,
                title: t.keybinding_action_label(UiKeyAction::OpenSettings),
                description: t.keybinding_action_desc(UiKeyAction::OpenSettings),
                keywords: "keybinding shortcut settings ctrl+, キーバインド 設定 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 7,
                title: t.keybinding_action_label(UiKeyAction::OpenCommandPalette),
                description: t.keybinding_action_desc(UiKeyAction::OpenCommandPalette),
                keywords: "keybinding shortcut command palette ctrl+shift+p キーバインド コマンドパレット 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 8,
                title: t.keybinding_action_label(UiKeyAction::CycleScope),
                description: t.keybinding_action_desc(UiKeyAction::CycleScope),
                keywords: "keybinding shortcut scope global app ctrl+f キーバインド 範囲 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 9,
                title: t.keybinding_action_label(UiKeyAction::NewItem),
                description: t.keybinding_action_desc(UiKeyAction::NewItem),
                keywords: "keybinding shortcut new snippet later secret ctrl+shift+a キーバインド 新規 作成 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 10,
                title: t.keybinding_action_label(UiKeyAction::ToggleCompact),
                description: t.keybinding_action_desc(UiKeyAction::ToggleCompact),
                keywords: "keybinding shortcut compact mode ctrl+/ キーバインド コンパクト 快捷键 단축키",
            },
            SettingsSearchEntry {
                section: SettingsSection::Keybindings,
                item_idx: FIRST_UI_KEYBIND + 11,
                title: t.keybinding_action_label(UiKeyAction::ToggleExpandPreview),
                description: t.keybinding_action_desc(UiKeyAction::ToggleExpandPreview),
                keywords: "keybinding shortcut expand preview ctrl+l キーバインド 拡大 プレビュー 快捷键 단축키",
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
        self.settings_scroll
            .scroll_to_item(self.settings_scroll_index(self.settings_focus_idx));
        let focus = self.settings_focus.clone();
        window.focus(&focus, cx);
        self.sync_focus = None;
        if section == SettingsSection::Sync {
            self.refresh_sync_dashboard(cx);
            self.poll_sync_setup(cx);
        } else if section == SettingsSection::PrivacyAndSecrets {
            self.refresh_vault_key_status(cx);
            cx.notify();
        } else if section == SettingsSection::Keybindings {
            self.refresh_shortcuts_inspection(cx);
            cx.notify();
        } else {
            cx.notify();
        }
    }

    pub(super) fn render_settings_search_results(&self, cx: &mut Context<Self>) -> AnyElement {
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
                        t.clear_search(),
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
}
