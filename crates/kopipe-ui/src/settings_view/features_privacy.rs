use super::SettingValue;
use crate::{KopipeWindow, backend, chrome, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::*;
use kopipe_core::{PasswordManagerPolicy, PasteStrategy, UiLanguage, VaultKeyStorage};
use kopipe_store::KeyLocation;

impl KopipeWindow {
    pub(super) fn render_settings_features_section(&self, cx: &mut Context<Self>) -> AnyElement {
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
            .child({
                let edit_key = self.key_label(kopipe_core::UiKeyAction::EditSelected);
                let img_desc = match t.0 {
                    kopipe_core::UiLanguage::En => format!(
                        "Crop, highlight, mosaic-redact, arrow, text, and resize copied images directly inside kopipe ({edit_key})."
                    ),
                    kopipe_core::UiLanguage::Ja => format!(
                        "コピーした画像を kopipe の中で切り抜き・ハイライト・モザイク・矢印・文字・サイズ変更できます（{edit_key}）。"
                    ),
                    kopipe_core::UiLanguage::Zh => format!(
                        "在 kopipe 内直接裁剪、高亮、打码、画箭头、标注并调整图片尺寸（{edit_key}）。"
                    ),
                    kopipe_core::UiLanguage::Ko => format!(
                        "복사한 이미지를 kopipe 안에서 바로 자르기, 강조, 모자이크, 화살표, 텍스트, 크기 조절할 수 있습니다({edit_key})."
                    ),
                };
                self.setting_card(
                    5,
                    "feat-imgedit",
                    t.pick(
                        "Inline Image Editor",
                        "アプリ内画像エディター",
                        "内置图片编辑器",
                        "내장 이미지 편집기",
                    ),
                    img_desc,
                    SettingValue::Toggle(draft.features.image_editor),
                    cx,
                )
            })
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
            .child(self.setting_card(
                7,
                "feat-rich-text",
                t.rich_text_title(),
                t.rich_text_desc(),
                SettingValue::Toggle(draft.features.rich_text),
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn render_settings_privacy_section(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let key_storage = draft.privacy.vault_key_storage;
        let key_storage_options = vec![
            (
                t.pick("Auto", "自動", "自动", "자동"),
                key_storage == VaultKeyStorage::Auto,
            ),
            (
                t.pick("Keyring", "キーリング", "钥匙串", "키링"),
                key_storage == VaultKeyStorage::Keyring,
            ),
            (
                t.pick("File", "ファイル", "文件", "파일"),
                key_storage == VaultKeyStorage::File,
            ),
        ];
        let palette = &self.palette;
        let surf = self.surface_alpha();
        let light = palette.is_light();
        let ok_green = if light { 0x15803D } else { 0x4ADE80 };
        let amber = if light { 0xB45309 } else { 0xFBBF24 };
        let (key_badge_label, key_badge_color, key_detail_line) = match &self.vault_key_status {
            Some(st) => {
                let fp = st
                    .fingerprint
                    .as_deref()
                    .map(|f| format!(" · {f}"))
                    .unwrap_or_default();
                match st.location {
                    KeyLocation::OsKeyring => (
                        t.pick("OS Keyring", "OS キーリング", "系统钥匙串", "OS 키링"),
                        ok_green,
                        match t.0 {
                            UiLanguage::En => format!("Protected by OS Keyring{fp}"),
                            UiLanguage::Ja => format!("OS キーリングで保護中{fp}"),
                            UiLanguage::Zh => format!("已由系统钥匙串保护{fp}"),
                            UiLanguage::Ko => format!("OS 키링으로 보호 중{fp}"),
                        },
                    ),
                    KeyLocation::File => (
                        t.pick("File (0600)", "ファイル (0600)", "文件 (0600)", "파일 (0600)"),
                        if st.policy == VaultKeyStorage::Keyring {
                            amber
                        } else {
                            palette.accent
                        },
                        match t.0 {
                            UiLanguage::En => format!("Stored in 0600 file{fp}"),
                            UiLanguage::Ja => format!("0600 ファイルに保存中{fp}"),
                            UiLanguage::Zh => format!("保存在 0600 文件中{fp}"),
                            UiLanguage::Ko => format!("0600 파일에 저장 중{fp}"),
                        },
                    ),
                    KeyLocation::NotInitialized => (
                        t.pick("Not initialized", "未作成", "未初始化", "미초기화"),
                        if st.policy == VaultKeyStorage::Keyring && !st.keyring_available {
                            amber
                        } else {
                            palette.muted
                        },
                        if st.keyring_available {
                            t.pick(
                                "Created automatically on first secret (OS Keyring ready)",
                                "最初のシークレット登録時に自動生成（OS キーリング利用可能）",
                                "首次保存密钥时自动创建（系统钥匙串可用）",
                                "첫 시크릿 저장 시 자동 생성(OS 키링 사용 가능)",
                            )
                            .to_string()
                        } else {
                            t.pick(
                                "OS Keyring unavailable; Auto will fall back to 0600 file",
                                "OS キーリング未検出（自動では 0600 ファイルにフォールバック）",
                                "系统钥匙串不可用（自动模式将回退到 0600 文件）",
                                "OS 키링을 사용할 수 없음(자동 모드는 0600 파일로 폴백)",
                            )
                            .to_string()
                        },
                    ),
                }
            }
            None => (
                t.pick("Checking…", "確認中…", "检查中…", "확인 중…"),
                palette.muted,
                t.pick(
                    "Run `kopipe secret key-status` for details",
                    "詳細は `kopipe secret key-status` で確認できます",
                    "运行 `kopipe secret key-status` 查看详情",
                    "`kopipe secret key-status`로 상세 상태를 확인할 수 있습니다",
                )
                .to_string(),
            ),
        };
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
            .child(self.setting_card(
                3,
                "priv-vault-key-storage",
                t.pick(
                    "Vault Encryption Key Storage",
                    "Vault 暗号鍵の保管場所",
                    "密钥库主密钥存储方式",
                    "Vault 암호화 키 저장 위치",
                ),
                t.pick(
                    "Store the Vault key in your OS Keyring (Keychain / Credential Manager / Secret Service). Auto migrates legacy vault.key and falls back to 0600 file on headless systems.",
                    "Vault 暗号鍵を OS キーリング（Keychain / 資格情報マネージャー / Secret Service）に保管します。自動では従来の vault.key を安全に移行し、ヘッドレス環境では 0600 ファイルにフォールバックします。",
                    "将密钥库主密钥存入系统钥匙串（Keychain / 凭据管理器 / Secret Service）。自动模式会安全迁移旧 vault.key，无桌面环境回退到 0600 文件。",
                    "Vault 암호화 키를 OS 키링(Keychain / 자격 증명 관리자 / Secret Service)에 저장합니다. 자동 모드는 기존 vault.key를 마이그레이션하고 헤드리스 환경에서는 0600 파일로 폴백합니다.",
                ),
                SettingValue::Segmented {
                    options: key_storage_options,
                    on_pick: |this, oi| {
                        this.settings_draft.privacy.vault_key_storage = [
                            VaultKeyStorage::Auto,
                            VaultKeyStorage::Keyring,
                            VaultKeyStorage::File,
                        ][oi.min(2)];
                    },
                },
                cx,
            ))
            .child(
                div()
                    .id("vault-key-status-card")
                    .test_support()
                    .flex_shrink_0()
                    .v_flex()
                    .gap_1p5()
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
                                    .child(icons::icon_glyph(icons::LOCK, rgb(palette.accent)))
                                    .child(t.pick(
                                        "VAULT KEY STATUS",
                                        "VAULT 暗号鍵ステータス",
                                        "密钥库主密钥状态",
                                        "VAULT 암호화 키 상태",
                                    )),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(hex_alpha(key_badge_color, 0.14))
                                    .border_1()
                                    .border_color(hex_alpha(key_badge_color, 0.42))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(key_badge_color))
                                    .child(key_badge_label),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.muted))
                                    .truncate()
                                    .child(key_detail_line),
                            )
                            .child(
                                chrome::button(
                                    "vault-key-cmd-copy",
                                    icons::COPY,
                                    t.pick(
                                        "Copy backup cmd",
                                        "バックアップコマンド",
                                        "复制备份命令",
                                        "백업 명령 복사",
                                    ),
                                    None,
                                    chrome::ButtonTone::Secondary,
                                    palette,
                                )
                                .text_xs()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let write = backend::paste_text(
                                        "kopipe secret export-key".to_string(),
                                        PasteStrategy::CopyOnly,
                                        None,
                                    );
                                    let msg = this.l10n().command_copied();
                                    this.show_copy_result(write, msg, cx);
                                })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
