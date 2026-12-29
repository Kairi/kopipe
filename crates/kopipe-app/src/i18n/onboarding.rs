use super::L10n;
use crate::onboarding::OnboardingStep;
use kopipe_core::{DesktopKind, UiKeyAction};

impl L10n {
    pub fn keybindings_section_label(self) -> &'static str {
        self.pick("Keybindings", "キーバインド", "快捷键", "단축키")
    }

    pub fn keybindings_section_subtitle(self) -> &'static str {
        self.pick(
            "Set the keys that open kopipe and customize core popup shortcuts.",
            "kopipe を開くキーと、ポップアップ内の主な操作キーを設定します。",
            "设置打开 kopipe 的快捷键，并自定义弹窗内的常用操作按键。",
            "kopipe를 여는 키와 팝업 내부의 주요 단축키를 설정합니다.",
        )
    }

    pub fn keybinding_action_label(self, action: UiKeyAction) -> &'static str {
        match action {
            UiKeyAction::ToggleDetail => self.pick(
                "Toggle Simple / Detailed view",
                "シンプル画面と詳細画面を切り替え",
                "切换简洁 / 详细窗口",
                "간단한 창 / 자세한 창 전환",
            ),
            UiKeyAction::SelectRow => self.pick(
                "Select row for multi-paste",
                "複数貼り付け用に行を選択",
                "选择行以批量粘贴",
                "다중 붙여넣기 행 선택",
            ),
            UiKeyAction::TogglePin => self.pick(
                "Pin / unpin favorite",
                "ピン留め・解除",
                "置顶 / 取消置顶",
                "즐겨찾기 고정 / 해제",
            ),
            UiKeyAction::DeleteSelected => self.pick(
                "Move to Bin / delete",
                "ゴミ箱へ移動・削除",
                "移至回收站 / 删除",
                "휴지통 이동 / 삭제",
            ),
            UiKeyAction::EditSelected => self.pick(
                "Edit selected item",
                "選択項目を編集",
                "编辑所选项目",
                "선택 항목 편집",
            ),
            UiKeyAction::OpenReader => self.pick(
                "Open Reader View",
                "閲覧モードを開く",
                "打开阅读模式",
                "읽기 모드 열기",
            ),
            UiKeyAction::OpenSettings => self.pick(
                "Open Settings",
                "設定を開く",
                "打开设置",
                "설정 열기",
            ),
            UiKeyAction::OpenCommandPalette => self.pick(
                "Open Command Palette",
                "コマンドパレットを開く",
                "打开命令面板",
                "명령 팔레트 열기",
            ),
            UiKeyAction::CycleScope => self.pick(
                "Switch Global / App scope",
                "検索範囲（全体 / アプリ）を切り替え",
                "切换全局 / 应用范围",
                "전체 / 현재 앱 범위 전환",
            ),
            UiKeyAction::NewItem => self.pick(
                "Create note / snippet / secret",
                "後で貼る・スニペット・シークレットを作成",
                "新建稍后粘贴 / 片段 / 密钥",
                "새 메모 / 스니펫 / 시크릿 만들기",
            ),
            UiKeyAction::ToggleCompact => self.pick(
                "Toggle Compact mode",
                "1ペイン / 2ペイン表示を切り替え",
                "切换单栏 / 双栏模式",
                "컴팩트 모드 전환",
            ),
            UiKeyAction::ToggleExpandPreview => self.pick(
                "Expand preview pane",
                "プレビュー欄を拡大",
                "展开预览栏",
                "미리보기 창 확대",
            ),
        }
    }

    pub fn keybinding_action_desc(self, action: UiKeyAction) -> &'static str {
        match action {
            UiKeyAction::ToggleDetail => self.pick(
                "Switch between the minimal list and the full tabbed window.",
                "検索欄だけの画面と、タブ・プレビュー付き画面を切り替えます。",
                "在简洁列表与完整标签预览窗口之间切换。",
                "간단한 목록과 탭·미리보기 창 사이를 전환합니다.",
            ),
            UiKeyAction::SelectRow => self.pick(
                "Pick multiple rows in numbered order, even across different searches.",
                "検索をまたいでも複数の行を番号順に選べます。",
                "按编号多选内容，切换搜索条件后依然保留。",
                "다른 검색 결과를 오가며 여러 행을 번호순으로 선택합니다.",
            ),
            UiKeyAction::TogglePin => self.pick(
                "Keep a copy in Favorites so automatic retention never removes it.",
                "お気に入りに残し、自動整理の対象から外します。",
                "保留在收藏中，避免被自动清理。",
                "자동 정리에 삭제되지 않도록 즐겨찾기에 고정합니다.",
            ),
            UiKeyAction::DeleteSelected => self.pick(
                "Move history items to Bin, or review permanent deletion in Bin, Snippets, and Keyring.",
                "履歴はゴミ箱へ移し、ゴミ箱・スニペット・シークレットでは完全削除を確認します。",
                "将历史移至回收站，或在回收站、片段和密钥中确认永久删除。",
                "기록은 휴지통으로 보내고 휴지통·스니펫·시크릿에서는 영구 삭제를 확인합니다.",
            ),
            UiKeyAction::EditSelected => self.pick(
                "Edit text inline or annotate an image before pasting.",
                "テキストのインライン編集や画像の注釈編集を開きます。",
                "行内编辑文本，或对图片进行标注与裁剪。",
                "텍스트를 바로 수정하거나 이미지 편집기를 엽니다.",
            ),
            UiKeyAction::OpenReader => self.pick(
                "Read long text or view an enlarged image with keyboard navigation.",
                "長文の閲覧や画像の拡大表示をキーボードだけで操作できます。",
                "使用纯键盘浏览长文本或查看大图。",
                "키보드만으로 긴 글을 읽거나 이미지를 확대합니다.",
            ),
            UiKeyAction::OpenSettings => self.pick(
                "Open or close the Settings panel.",
                "設定画面を開閉します。",
                "打开或关闭设置面板。",
                "설정 화면을 열거나 닫습니다.",
            ),
            UiKeyAction::OpenCommandPalette => self.pick(
                "Search any action, tab, or tool by name.",
                "コマンドやタブを名前で検索して実行します。",
                "按名称搜索并执行任意命令、标签页或工具。",
                "이름으로 명령, 탭, 도구를 검색해 실행합니다.",
            ),
            UiKeyAction::CycleScope => self.pick(
                "Filter clips to the app you came from, or search across all apps.",
                "直前に使っていたアプリだけに絞るか、すべてを対象にするか切り替えます。",
                "仅筛选来自当前应用的记录，或搜索全部应用。",
                "직전 앱의 항목만 보거나 전체 앱에서 검색합니다.",
            ),
            UiKeyAction::NewItem => self.pick(
                "Write a note in Later, or add an entry in Snippets, AI, or Keyring.",
                "「後で貼る」のメモや、スニペット・AI・シークレットの新規項目を作ります。",
                "编写稍后粘贴笔记，或在片段、AI、密钥中新建条目。",
                "나중에 붙여넣기 메모나 스니펫·AI·시크릿 새 항목을 만듭니다.",
            ),
            UiKeyAction::ToggleCompact => self.pick(
                "Hide or show the right-hand preview pane in the detailed window.",
                "詳細画面の右側プレビュー欄を隠したり表示したりします。",
                "在详细窗口中隐藏或显示右侧预览栏。",
                "자세한 창에서 오른쪽 미리보기 창을 숨기거나 표시합니다.",
            ),
            UiKeyAction::ToggleExpandPreview => self.pick(
                "Give the preview pane the full width of the window.",
                "プレビュー欄をウィンドウ全体へ広げます。",
                "将预览栏展开至整个窗口宽度。",
                "미리보기 영역을 창 전체 너비로 넓힙니다.",
            ),
        }
    }

    pub fn ui_keybind_recording_hint(self) -> &'static str {
        self.pick(
            "Press a key combination (Ctrl/Alt/Super + key, Space, or F1–F24). Backspace resets to default, Esc cancels.",
            "新しいキーを押してください（Ctrl/Alt/Super + キー、Space、F1–F24）。Backspace で初期値、Esc で中止。",
            "请按下新快捷键（Ctrl/Alt/Super + 按键、Space 或 F1–F24）。Backspace 恢复默认，Esc 取消。",
            "새 단축키를 누르세요 (Ctrl/Alt/Super + 키, Space, F1–F24). Backspace는 기본값 복원, Esc는 취소.",
        )
    }

    pub fn ui_keybind_card_hint(self) -> &'static str {
        self.pick(
            "Click or press Enter, then press a new key. Save with Ctrl+S.",
            "クリックまたは Enter のあと新しいキーを押し、Ctrl+S で保存します。",
            "点击或按 Enter 后按下新快捷键，再按 Ctrl+S 保存。",
            "클릭하거나 Enter를 누른 뒤 새 키를 입력하고 Ctrl+S로 저장하세요.",
        )
    }

    pub fn reset_keybindings_btn(self) -> &'static str {
        self.pick(
            "Reset keybindings",
            "キーバインドを初期値に戻す",
            "重置快捷键",
            "단축키 초기화",
        )
    }

    pub fn desktop_shortcut_guide_title(self, desktop: DesktopKind) -> &'static str {
        match desktop {
            DesktopKind::Hyprland => self.pick(
                "Hyprland shortcuts (managed automatically)",
                "Hyprland ショートカット（自動反映）",
                "Hyprland 快捷键（自动写入配置）",
                "Hyprland 단축키 (자동 관리)",
            ),
            DesktopKind::Sway => self.pick(
                "Sway shortcuts (managed automatically)",
                "Sway ショートカット（自動反映）",
                "Sway 快捷键（自动写入配置）",
                "Sway 단축키 (자동 관리)",
            ),
            DesktopKind::Gnome => self.pick(
                "Set a shortcut in GNOME Settings",
                "GNOME 設定でショートカットを登録",
                "在 GNOME 设置中绑定快捷键",
                "GNOME 설정에서 단축키 지정",
            ),
            DesktopKind::Kde => self.pick(
                "Set a shortcut in KDE System Settings",
                "KDE システム設定でショートカットを登録",
                "在 KDE 系统设置中绑定快捷键",
                "KDE 시스템 설정에서 단축키 지정",
            ),
            DesktopKind::LinuxOther => self.pick(
                "Bind this command in your window manager",
                "お使いのデスクトップ設定でこのコマンドを割り当て",
                "在桌面环境或窗口管理器中绑定此命令",
                "데스크톱 또는 창 관리자에서 이 명령을 바인딩",
            ),
            DesktopKind::MacOs => self.pick(
                "Set a shortcut on macOS (Shortcuts / Raycast)",
                "macOS でショートカットを設定（ショートカットアプリ等）",
                "在 macOS 中设置快捷键（快捷指令 / Raycast）",
                "macOS에서 단축키 설정 (단축어 / Raycast)",
            ),
            DesktopKind::Windows => self.pick(
                "Set a shortcut on Windows (Start menu / PowerToys)",
                "Windows でショートカットを設定（スタートメニュー等）",
                "在 Windows 中设置快捷键（开始菜单 / PowerToys）",
                "Windows에서 단축키 설정 (시작 메뉴 / PowerToys)",
            ),
        }
    }

    pub fn desktop_shortcut_guide_body(self, desktop: DesktopKind) -> &'static str {
        match desktop {
            DesktopKind::Hyprland => self.pick(
                "kopipe writes a managed block to your Hyprland config, checks conflicts, and reloads safely.",
                "Hyprland 設定に管理ブロックを書き込み、競合チェック付きで安全に再読み込みします。",
                "kopipe 会向 Hyprland 配置写入受管区块、检查冲突并安全重载。",
                "Hyprland 설정에 관리 블록을 기록하고 충돌을 확인한 뒤 안전하게 다시 불러옵니다.",
            ),
            DesktopKind::Sway => self.pick(
                "kopipe writes a managed bindsym block to ~/.config/sway/config, checks conflicts, and reloads safely.",
                "~/.config/sway/config に管理ブロックを書き込み、競合チェック付きで安全に再読み込みします。",
                "kopipe 会向 ~/.config/sway/config 写入受管 bindsym 区块、检查冲突并安全重载。",
                "~/.config/sway/config에 관리 bindsym 블록을 기록하고 충돌을 확인한 뒤 안전하게 다시 불러옵니다.",
            ),
            DesktopKind::Gnome => self.pick(
                "Open Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts, then paste the command below.",
                "設定 → キーボード → ショートカットの表示とカスタマイズ → 独自ショートカットを開き、下のコマンドを貼り付けてください。",
                "打开 设置 → 键盘 → 查看并自定义快捷键 → 自定义快捷键，然后粘贴下方命令。",
                "설정 → 키보드 → 단축키 보기 및 사용자 지정 → 사용자 지정 단축키에서 아래 명령을 붙여넣으세요.",
            ),
            DesktopKind::Kde => self.pick(
                "Open System Settings → Keyboard → Shortcuts → Add New → Command or Script, then paste the command below.",
                "システム設定 → キーボード → ショートカット → 新規追加 → コマンドまたはスクリプトを開き、下のコマンドを貼り付けてください。",
                "打开 系统设置 → 键盘 → 快捷键 → 添加新的 → 命令或脚本，然后粘贴下方命令。",
                "시스템 설정 → 키보드 → 단축키 → 새로 추가 → 명령 또는 스크립트에서 아래 명령을 붙여넣으세요.",
            ),
            DesktopKind::LinuxOther => self.pick(
                "Copy the command below and assign an unused global shortcut in your desktop settings.",
                "下のコマンドをコピーし、お使いのデスクトップ環境で空いているショートカットに割り当ててください。",
                "复制下方命令，并在桌面环境设置中为其分配一个未占用的全局快捷键。",
                "아래 명령을 복사해 데스크톱 설정에서 비어 있는 전역 단축키에 할당하세요.",
            ),
            DesktopKind::MacOs => self.pick(
                "Assign a shortcut to the command below in Shortcuts, Automator, or Raycast. Grant Accessibility permission for automatic paste.",
                "下のコマンドをショートカットアプリや Raycast に割り当ててください。自動貼り付けには「アクセシビリティ」権限が必要です。",
                "在快捷指令、自动操作或 Raycast 中为下方命令设置快捷键。自动粘贴需要授予辅助功能权限。",
                "단축어 앱이나 Raycast에서 아래 명령에 단축키를 지정하세요. 자동 붙여넣기에는 손쉬운 사용 권한이 필요합니다.",
            ),
            DesktopKind::Windows => self.pick(
                "Open the Kopipe Start menu shortcut properties to assign a Shortcut key, or bind the command below in PowerToys.",
                "スタートメニューの Kopipe ショートカットのプロパティでショートカットキーを設定するか、PowerToys 等に下のコマンドを登録してください。",
                "在开始菜单 Kopipe 快捷方式属性中设置快捷键，或在 PowerToys 等工具中绑定下方命令。",
                "시작 메뉴 Kopipe 바로 가기 속성에서 바로 가기 키를 지정하거나 PowerToys 등에 아래 명령을 등록하세요.",
            ),
        }
    }

    pub fn onboarding_title(self) -> &'static str {
        self.pick(
            "Welcome to kopipe",
            "kopipe へようこそ",
            "欢迎使用 kopipe",
            "kopipe에 오신 것을 환영합니다",
        )
    }

    pub fn onboarding_step_label(self, step: OnboardingStep) -> &'static str {
        match step {
            OnboardingStep::Setup => self.pick("1. Setup", "1. 初期設定", "1. 基础设置", "1. 기본 설정"),
            OnboardingStep::Search => self.pick("2. Search", "2. 検索を試す", "2. 体验搜索", "2. 검색 체험"),
            OnboardingStep::MultiPaste => self.pick("3. Multi-paste", "3. まとめて貼る", "3. 批量粘贴", "3. 순서대로 붙여넣기"),
            OnboardingStep::Explore => self.pick("4. Ready", "4. 詳細と完了", "4. 详细与完成", "4. 완료"),
        }
    }

    pub fn onboarding_step_heading(self, step: OnboardingStep) -> &'static str {
        match step {
            OnboardingStep::Setup => self.pick(
                "Set your language, theme, and launch shortcut",
                "言語・テーマ・起動キーを整えましょう",
                "设置语言、主题和启动快捷键",
                "언어, 테마, 실행 단축키를 설정하세요",
            ),
            OnboardingStep::Search => self.pick(
                "Find an earlier clip without switching input mode",
                "IME を切り替えずに、覚えている言葉で探せます",
                "无需切换输入法，直接输入关键词即可找到内容",
                "입력기를 바꾸지 않고도 기억나는 단어로 바로 찾으세요",
            ),
            OnboardingStep::MultiPaste => self.pick(
                "Select two clips and paste them in numbered order",
                "複数のコピーを番号順に選んで、一度に貼り付けられます",
                "按编号选择多条内容，一次按顺序粘贴",
                "여러 항목을 번호순으로 골라 한 번에 붙여넣으세요",
            ),
            OnboardingStep::Explore => self.pick(
                "Switch views and check shortcuts anytime",
                "詳細画面の切り替えとキー一覧をいつでも呼び出せます",
                "随时切换详细视图并查看当前场景快捷键",
                "자세한 창 전환과 단축키 가이드를 언제든 열어보세요",
            ),
        }
    }

    pub fn onboarding_search_hint(self) -> &'static str {
        self.pick(
            "Practice data only (your history is untouched). Try typing \"fri\" or \"shipping\".",
            "練習用データです（実際の履歴は汚れません）。「kaigi」や「kensaku」と打ってみましょう。",
            "仅使用练习数据（不会写入你的历史记录）。试试输入 \"huiyi\" 或 \"sousuo\"。",
            "연습용 데이터입니다(실제 기록은 변경되지 않습니다). \"검색\" 또는 \"rjator\"를 입력해 보세요.",
        )
    }

    pub fn onboarding_multi_paste_hint(self) -> &'static str {
        self.pick(
            "Press Ctrl+X (or Shift+↓ / click) to pick 2 practice items, then press Enter to paste them into the practice draft.",
            "練習リストから Ctrl+X（または Shift+↓ / クリック）で 2 件選び、Enter で下の模擬入力欄に順番どおり貼り付けてみましょう。",
            "按 Ctrl+X（或 Shift+↓ / 点击）选中 2 条练习记录，然后按 Enter 按顺序粘贴到下方模拟草稿区。",
            "연습 목록에서 Ctrl+X(또는 Shift+↓ / 클릭)로 2개를 고른 뒤 Enter를 눌러 아래 연습 입력란에 순서대로 붙여넣어 보세요.",
        )
    }

    pub fn onboarding_explore_hint(self) -> &'static str {
        self.pick(
            "Try toggling the Simple ↔ Detailed preview below, or open the Keyboard Guide (Hold Ctrl for 850ms).",
            "下のシンプル ↔ 詳細プレビューを切り替えるか、Ctrl 長押し（またはボタン）でキーボードガイドを開いてみましょう。",
            "试试在下方切换简洁 ↔ 详细预览，或长按 Ctrl（或点击按钮）打开快捷键指南。",
            "아래에서 간단 ↔ 자세히 미리보기를 전환하거나 Ctrl을 길게 눌러 단축키 가이드를 열어보세요.",
        )
    }

    pub fn start_tutorial_label(self) -> &'static str {
        self.pick(
            "Start interactive tutorial",
            "チュートリアルを開始",
            "开始交互教程",
            "대화형 튜토리얼 시작",
        )
    }

    pub fn configure_keybindings_label(self) -> &'static str {
        self.pick(
            "Configure keybindings",
            "キーバインドを設定",
            "配置快捷键",
            "단축키 설정",
        )
    }
}

#[cfg(test)]
mod onboarding_i18n_tests {
    use super::*;
    use kopipe_core::UiLanguage;

    #[test]
    fn all_onboarding_and_keybinding_strings_are_non_empty_in_all_four_languages() {
        for lang in [UiLanguage::En, UiLanguage::Ja, UiLanguage::Zh, UiLanguage::Ko] {
            let t = L10n(lang);
            assert!(!t.keybindings_section_label().is_empty());
            assert!(!t.keybindings_section_subtitle().is_empty());
            assert!(!t.onboarding_title().is_empty());
            assert!(!t.start_tutorial_label().is_empty());
            for action in UiKeyAction::ALL {
                assert!(!t.keybinding_action_label(action).is_empty());
                assert!(!t.keybinding_action_desc(action).is_empty());
            }
            for desktop in [
                DesktopKind::Hyprland,
                DesktopKind::Sway,
                DesktopKind::Gnome,
                DesktopKind::Kde,
                DesktopKind::LinuxOther,
                DesktopKind::MacOs,
                DesktopKind::Windows,
            ] {
                assert!(!t.desktop_shortcut_guide_title(desktop).is_empty());
                assert!(!t.desktop_shortcut_guide_body(desktop).is_empty());
            }
            for step in OnboardingStep::ALL {
                assert!(!t.onboarding_step_label(step).is_empty());
                assert!(!t.onboarding_step_heading(step).is_empty());
            }
        }
    }
}
