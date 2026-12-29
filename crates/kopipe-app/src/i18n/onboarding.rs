use super::L10n;
use crate::onboarding::OnboardingStep;
use kopipe_core::{DesktopKind, UiKeyAction};

impl L10n {
    pub fn keybindings_section_label(self) -> &'static str {
        self.pick("Keybindings", "キーバインド", "快捷键", "단축키")
    }

    pub fn keybindings_section_subtitle(self) -> &'static str {
        self.pick(
            "Choose the keys that open kopipe and the main keys inside it.",
            "kopipe を開くキーと、画面内でよく使うキーを設定します。",
            "设置打开 kopipe 的快捷键，以及窗口内的常用快捷键。",
            "kopipe를 여는 키와 창 안에서 자주 쓰는 키를 설정합니다.",
        )
    }

    pub fn keybinding_action_label(self, action: UiKeyAction) -> &'static str {
        match action {
            UiKeyAction::ToggleDetail => self.pick(
                "Switch between simple and detailed window",
                "シンプルな画面と詳細画面を切り替え",
                "切换简洁 / 详细窗口",
                "간단한 창 / 자세한 창 전환",
            ),
            UiKeyAction::SelectRow => self.pick(
                "Select several rows",
                "複数の行を選択",
                "选择多行",
                "여러 행 선택",
            ),
            UiKeyAction::TogglePin => self.pick(
                "Pin or unpin",
                "ピン留め / 解除",
                "置顶 / 取消置顶",
                "고정 / 고정 해제",
            ),
            UiKeyAction::DeleteSelected => self.pick(
                "Delete",
                "削除",
                "删除",
                "삭제",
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
                "Switch search scope",
                "検索範囲を切り替え",
                "切换搜索范围",
                "검색 범위 전환",
            ),
            UiKeyAction::NewItem => self.pick(
                "Create a new item",
                "新規作成",
                "新建项目",
                "새 항목 만들기",
            ),
            UiKeyAction::ToggleCompact => self.pick(
                "Toggle Compact mode",
                "コンパクト表示を切り替え",
                "切换紧凑模式",
                "컴팩트 모드 전환",
            ),
            UiKeyAction::ToggleExpandPreview => self.pick(
                "Expand preview",
                "プレビューを広げる",
                "放大预览",
                "미리보기 넓히기",
            ),
        }
    }

    pub fn keybinding_action_desc(self, action: UiKeyAction) -> &'static str {
        match action {
            UiKeyAction::ToggleDetail => self.pick(
                "The simple window shows a search field and a list. The detailed one adds tabs and a preview.",
                "シンプルな画面は検索欄と一覧だけ、詳細画面はタブとプレビュー付きです。",
                "简洁窗口只有搜索栏和列表，详细窗口还有标签页和预览。",
                "간단한 창에는 검색창과 목록만, 자세한 창에는 탭과 미리보기도 있습니다.",
            ),
            UiKeyAction::SelectRow => self.pick(
                "Rows are pasted in the order you pick them. The selection stays when you change the search.",
                "選んだ順に番号が付き、その順で貼り付けます。検索語を変えても選択は残ります。",
                "按选择的先后编号，并按此顺序粘贴。更改搜索词后选择仍会保留。",
                "고른 순서대로 번호가 붙고 그 순서로 붙여넣습니다. 검색어를 바꿔도 선택은 유지됩니다.",
            ),
            UiKeyAction::TogglePin => self.pick(
                "Pinned items stay in Favorites and are never cleaned up automatically.",
                "「お気に入り」に残り、自動では削除されません。",
                "置顶后保留在收藏中，不会被自动清理。",
                "고정하면 즐겨찾기에 남고 자동으로 삭제되지 않습니다.",
            ),
            UiKeyAction::DeleteSelected => self.pick(
                "History items move to Bin. In Bin, Snippets and Keyring, kopipe asks before deleting for good.",
                "履歴はゴミ箱に移ります。ゴミ箱・スニペット・シークレットでは、確認してから完全に削除します。",
                "历史记录会移至回收站。在回收站、片段和密钥中，会先确认再永久删除。",
                "기록은 휴지통으로 이동합니다. 휴지통·스니펫·시크릿에서는 확인한 뒤 영구 삭제합니다.",
            ),
            UiKeyAction::EditSelected => self.pick(
                "Change text or mark up an image before you paste it.",
                "貼り付ける前に、文を直したり画像に書き込んだりできます。",
                "粘贴前修改文本，或标注、裁剪图片。",
                "붙여넣기 전에 텍스트를 고치거나 이미지에 표시를 넣습니다.",
            ),
            UiKeyAction::OpenReader => self.pick(
                "Read long text or enlarge an image without the mouse.",
                "長い文や画像を大きく表示し、キーボードだけで読めます。",
                "放大显示长文本或图片，只用键盘即可浏览。",
                "긴 글이나 이미지를 크게 띄우고 키보드만으로 봅니다.",
            ),
            UiKeyAction::OpenSettings => self.pick(
                "Change the language, theme, keys and more.",
                "言語、テーマ、キーなどを変えられます。",
                "更改语言、主题、快捷键等。",
                "언어, 테마, 단축키 등을 바꿉니다.",
            ),
            UiKeyAction::OpenCommandPalette => self.pick(
                "Find a command or tab by name and run it.",
                "コマンドやタブを名前で探して実行します。",
                "按名称查找命令或标签页并执行。",
                "명령이나 탭을 이름으로 찾아 실행합니다.",
            ),
            UiKeyAction::CycleScope => self.pick(
                "Show copies from all apps, or only from the app you were using.",
                "すべてのアプリを探すか、直前に使っていたアプリのコピーだけに絞ります。",
                "搜索所有应用的记录，或只看刚才所用应用的记录。",
                "모든 앱에서 찾거나 방금 쓰던 앱에서 복사한 항목만 봅니다.",
            ),
            UiKeyAction::NewItem => self.pick(
                "Write a note in Later, or add an item in Snippets, AI or Keyring.",
                "「後で貼る」に文を書くか、スニペット・AI・シークレットに項目を追加します。",
                "在“稍后粘贴”中写一段文字，或在片段、AI、密钥中添加项目。",
                "‘나중에’에 글을 쓰거나 스니펫·AI·시크릿에 항목을 추가합니다.",
            ),
            UiKeyAction::ToggleCompact => self.pick(
                "Hide or show the preview on the right of the detailed window.",
                "詳細画面の右側にあるプレビューを隠すか、表示します。",
                "隐藏或显示详细窗口右侧的预览。",
                "자세한 창 오른쪽의 미리보기를 숨기거나 표시합니다.",
            ),
            UiKeyAction::ToggleExpandPreview => self.pick(
                "Use the whole window for the preview. Press again to go back.",
                "プレビューをウィンドウ全体に広げます。もう一度押すと戻ります。",
                "用整个窗口显示预览，再按一次返回。",
                "미리보기를 창 전체로 넓힙니다. 다시 누르면 돌아갑니다.",
            ),
        }
    }

    pub fn ui_keybind_recording_hint(self) -> &'static str {
        self.pick(
            "Press Ctrl, Alt or Super with a key, or F1–F24 alone (Space is for switching windows). Backspace restores default, Esc cancels.",
            "Ctrl・Alt・Super とキーを一緒に押すか、F1〜F24 を単独で押します（Space は画面切替用）。Backspace で初期値、Esc で中止。",
            "请将 Ctrl、Alt 或 Super 与其他键一起按下，或单独按 F1–F24（Space 用于切换窗口）。Backspace 恢复默认，Esc 取消。",
            "Ctrl·Alt·Super와 다른 키를 함께 누르거나 F1–F24를 단독으로 누르세요(Space는 창 전환용). Backspace 기본값, Esc 취소.",
        )
    }

    pub fn onboarding_search_placeholder(self) -> &'static str {
        self.pick(
            "Try typing a keyword (e.g. fri, shipping)…",
            "キーワードを入力（例: kaigi, kensaku）…",
            "试试输入关键词（如 huiyi、sousuo）…",
            "키워드를 입력해 보세요 (예: 검색, rjator)…",
        )
    }

    pub fn reset_keybindings_btn(self) -> &'static str {
        self.pick(
            "Reset keys to default",
            "キーを初期値に戻す",
            "恢复默认快捷键",
            "단축키를 기본값으로 되돌리기",
        )
    }

    pub fn desktop_shortcut_guide_title(self, desktop: DesktopKind) -> &'static str {
        match desktop {
            DesktopKind::Hyprland => self.pick(
                "Hyprland: kopipe sets the keys for you",
                "Hyprland では kopipe がキーを登録します",
                "在 Hyprland 中由 kopipe 设置快捷键",
                "Hyprland에서는 kopipe가 키를 등록합니다",
            ),
            DesktopKind::Sway => self.pick(
                "Sway: kopipe sets the keys for you",
                "Sway では kopipe がキーを登録します",
                "在 Sway 中由 kopipe 设置快捷键",
                "Sway에서는 kopipe가 키를 등록합니다",
            ),
            DesktopKind::Gnome => self.pick(
                "Add a shortcut in GNOME Settings",
                "GNOME の「設定」でキーを登録",
                "在 GNOME 设置中添加快捷键",
                "GNOME 설정에서 단축키 추가",
            ),
            DesktopKind::Kde => self.pick(
                "Add a shortcut in KDE System Settings",
                "KDE の「システム設定」でキーを登録",
                "在 KDE 系统设置中添加快捷键",
                "KDE 시스템 설정에서 단축키 추가",
            ),
            DesktopKind::LinuxOther => self.pick(
                "Add a shortcut in your desktop's settings",
                "お使いのデスクトップの設定でキーを登録",
                "在桌面环境的设置中添加快捷键",
                "데스크톱 설정에서 단축키 추가",
            ),
            DesktopKind::MacOs => self.pick(
                "Add a shortcut on macOS",
                "macOS でキーを登録",
                "在 macOS 中添加快捷键",
                "macOS에서 단축키 추가",
            ),
            DesktopKind::Windows => self.pick(
                "Add a shortcut on Windows",
                "Windows でキーを登録",
                "在 Windows 中添加快捷键",
                "Windows에서 단축키 추가",
            ),
        }
    }

    pub fn desktop_shortcut_guide_body(self, desktop: DesktopKind) -> &'static str {
        match desktop {
            DesktopKind::Hyprland => self.pick(
                "kopipe checks that the keys are free, adds them to your Hyprland config and reloads it. If that fails, it restores the file.",
                "キーが空いているか確かめて Hyprland の設定に追加し、再読み込みします。失敗したときは元の設定に戻します。",
                "kopipe 会先确认快捷键未被占用，再写入 Hyprland 配置并重新加载。如果失败，会恢复原来的文件。",
                "키가 비어 있는지 확인한 뒤 Hyprland 설정에 추가하고 다시 불러옵니다. 실패하면 원래 파일로 되돌립니다.",
            ),
            DesktopKind::Sway => self.pick(
                "kopipe checks that the keys are free, adds them to ~/.config/sway/config and reloads Sway. If that fails, it restores the file.",
                "キーが空いているか確かめて ~/.config/sway/config に追加し、Sway を再読み込みします。失敗したときは元の設定に戻します。",
                "kopipe 会先确认快捷键未被占用，再写入 ~/.config/sway/config 并重新加载 Sway。如果失败，会恢复原来的文件。",
                "키가 비어 있는지 확인한 뒤 ~/.config/sway/config에 추가하고 Sway를 다시 불러옵니다. 실패하면 원래 파일로 되돌립니다.",
            ),
            DesktopKind::Gnome => self.pick(
                "Open Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts. Add a shortcut, paste the command below and choose a key.",
                "「設定」→「キーボード」→「ショートカットの表示とカスタマイズ」→「カスタムショートカット」で項目を追加し、下のコマンドを貼り付けてキーを選びます。",
                "打开“设置”→“键盘”→“查看及自定义快捷键”→“自定义快捷键”，添加一项，粘贴下方命令并选择按键。",
                "설정 → 키보드 → 바로 가기 보기 및 사용자 설정 → 바로 가기 사용자 설정에서 항목을 추가하고 아래 명령을 붙여넣은 뒤 키를 고르세요.",
            ),
            DesktopKind::Kde => self.pick(
                "Open System Settings → Keyboard → Shortcuts. Add a command or script, paste the command below and choose a key.",
                "「システム設定」→「キーボード」→「ショートカット」でコマンドを追加し、下のコマンドを貼り付けてキーを選びます。",
                "打开“系统设置”→“键盘”→“快捷键”，添加命令或脚本，粘贴下方命令并选择按键。",
                "시스템 설정 → 키보드 → 단축키에서 명령 또는 스크립트를 추가하고 아래 명령을 붙여넣은 뒤 키를 고르세요.",
            ),
            DesktopKind::LinuxOther => self.pick(
                "Copy the command below and give it a free key in your desktop's keyboard settings.",
                "下のコマンドをコピーし、デスクトップのキーボード設定で空いているキーに割り当てます。",
                "复制下方命令，在桌面环境的键盘设置中为它分配一个未被占用的快捷键。",
                "아래 명령을 복사해 데스크톱의 키보드 설정에서 비어 있는 키에 할당하세요.",
            ),
            DesktopKind::MacOs => self.pick(
                "In the Shortcuts app, add Run Shell Script with the command below and give it a key. Raycast works too. Automatic paste needs Accessibility permission.",
                "「ショートカット」アプリの「シェルスクリプトを実行」に下のコマンドを入れ、キーを割り当てます。Raycast でも登録できます。自動貼り付けには「アクセシビリティ」の許可が必要です。",
                "在“快捷指令”App 中添加“运行 Shell 脚本”，填入下方命令并指定按键。也可以使用 Raycast。自动粘贴需要“辅助功能”权限。",
                "단축어 앱에서 ‘셸 스크립트 실행’에 아래 명령을 넣고 키를 지정하세요. Raycast도 쓸 수 있습니다. 자동 붙여넣기에는 ‘손쉬운 사용’ 권한이 필요합니다.",
            ),
            DesktopKind::Windows => self.pick(
                "In the Start menu, open the properties of the Kopipe shortcut and set a Shortcut key. You can also use the command below in PowerToys.",
                "スタートメニューにある Kopipe のプロパティを開き、「ショートカット キー」を設定します。PowerToys に下のコマンドを登録してもかまいません。",
                "打开开始菜单中 Kopipe 快捷方式的属性，设置“快捷键”。也可以在 PowerToys 中使用下方命令。",
                "시작 메뉴에 있는 Kopipe의 속성을 열고 ‘바로 가기 키’를 지정하세요. PowerToys에서 아래 명령을 써도 됩니다.",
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
            OnboardingStep::Setup => self.pick("1. Setup", "1. 初期設定", "1. 设置", "1. 설정"),
            OnboardingStep::Search => self.pick("2. Search", "2. 検索", "2. 搜索", "2. 검색"),
            OnboardingStep::MultiPaste => self.pick("3. Multi-paste", "3. まとめて貼る", "3. 批量粘贴", "3. 모아 붙여넣기"),
            OnboardingStep::Explore => self.pick("4. Ready", "4. 準備完了", "4. 准备就绪", "4. 준비 완료"),
        }
    }

    pub fn onboarding_step_heading(self, step: OnboardingStep) -> &'static str {
        match step {
            OnboardingStep::Setup => self.pick(
                "Choose your language, theme and the key that opens kopipe",
                "言語、テーマ、kopipe を開くキーを決めましょう",
                "选择语言、主题和打开 kopipe 的快捷键",
                "언어, 테마, kopipe를 여는 키를 정하세요",
            ),
            OnboardingStep::Search => self.pick(
                "Find an earlier copy by typing a few letters",
                "日本語入力に切り替えなくても、ローマ字のまま探せます",
                "不用切换输入法，直接输入拼音就能找到",
                "한/영을 바꾸지 않아도 바로 찾을 수 있습니다",
            ),
            OnboardingStep::MultiPaste => self.pick(
                "Pick two copies and paste them in one go",
                "2 件選んで、選んだ順に一度で貼り付けましょう",
                "选择两条记录，按选择的顺序一次粘贴",
                "두 항목을 고르고 고른 순서대로 한 번에 붙여넣으세요",
            ),
            OnboardingStep::Explore => self.pick(
                "See more when you need it",
                "詳しく見たいときの画面と、キーの調べ方です",
                "需要时，可以查看更多内容和快捷键",
                "필요할 때 자세한 창과 단축키를 확인하세요",
            ),
        }
    }

    pub fn onboarding_search_hint(self) -> &'static str {
        self.pick(
            "These are practice items. Your own history stays as it is. Type \"fri\" or \"shipping\".",
            "練習用の項目です。ご自身の履歴は変わりません。「kaigi」か「kensaku」と入力してみましょう。",
            "这些是练习内容，不会影响你的历史记录。试着输入“huiyi”或“sousuo”。",
            "연습용 항목이며 실제 기록은 바뀌지 않습니다. ‘검색’을 입력해 보세요. 영문 상태로 ‘rjator’라고 쳐도 찾습니다.",
        )
    }

    pub fn onboarding_multi_paste_hint(self, select_key: &str) -> String {
        match self.0 {
            kopipe_core::UiLanguage::En => format!(
                "Pick two items with {select_key}, Shift+↓ or a click. Then press Enter to paste them into the practice draft on the right."
            ),
            kopipe_core::UiLanguage::Ja => format!(
                "{select_key}、Shift+↓、クリックのどれかで 2 件選びます。Enter を押すと、右の練習用の下書きに順番どおり入ります。"
            ),
            kopipe_core::UiLanguage::Zh => format!(
                "用 {select_key}、Shift+↓ 或点击选择两条，再按 Enter，即可按顺序粘贴到右侧的练习草稿。"
            ),
            kopipe_core::UiLanguage::Ko => format!(
                "{select_key}, Shift+↓ 또는 클릭으로 두 항목을 고르세요. Enter를 누르면 오른쪽 연습용 초안에 순서대로 들어갑니다."
            ),
        }
    }

    pub fn onboarding_explore_hint(self, detail_key: &str) -> String {
        match self.0 {
            kopipe_core::UiLanguage::En => format!(
                "Press {detail_key} or click below to switch between the simple and the detailed window. Hold Ctrl for about a second to see the Keyboard Guide."
            ),
            kopipe_core::UiLanguage::Ja => format!(
                "{detail_key} か下のボタンで、シンプルな画面と詳細画面を切り替えてみましょう。Ctrl を 1 秒ほど押し続けると、キーボードガイドが開きます。"
            ),
            kopipe_core::UiLanguage::Zh => format!(
                "按 {detail_key} 或点击下方按钮，切换简洁窗口和详细窗口。按住 Ctrl 约一秒，会显示快捷键指南。"
            ),
            kopipe_core::UiLanguage::Ko => format!(
                "{detail_key} 키나 아래 버튼으로 간단한 창과 자세한 창을 전환해 보세요. Ctrl을 1초쯤 누르고 있으면 단축키 가이드가 열립니다."
            ),
        }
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
            "Change keys",
            "キーを変更",
            "更改快捷键",
            "단축키 변경",
        )
    }
}

#[cfg(test)]
mod onboarding_i18n_tests {
    use super::*;
    use crate::onboarding::OnboardingState;
    use kopipe_core::UiLanguage;

    #[test]
    fn all_onboarding_and_keybinding_strings_are_non_empty_in_all_four_languages() {
        for lang in [UiLanguage::En, UiLanguage::Ja, UiLanguage::Zh, UiLanguage::Ko] {
            let t = L10n(lang);
            for text in [
                t.keybindings_section_label(),
                t.keybindings_section_subtitle(),
                t.ui_keybind_recording_hint(),
                t.onboarding_search_placeholder(),
                t.reset_keybindings_btn(),
                t.onboarding_title(),
                t.onboarding_search_hint(),
                t.start_tutorial_label(),
                t.configure_keybindings_label(),
            ] {
                assert!(!text.is_empty());
            }
            assert!(t.onboarding_multi_paste_hint("Ctrl+G").contains("Ctrl+G"));
            assert!(t.onboarding_explore_hint("F9").contains("F9"));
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

    #[test]
    fn the_words_that_the_search_step_suggests_complete_it() {
        for (lang, words) in [
            (UiLanguage::En, ["fri", "shipping"]),
            (UiLanguage::Ja, ["kaigi", "kensaku"]),
            (UiLanguage::Zh, ["huiyi", "sousuo"]),
            (UiLanguage::Ko, ["검색", "rjator"]),
        ] {
            for word in words {
                assert!(L10n(lang).onboarding_search_hint().contains(word), "{word}");
                let mut state = OnboardingState::new();
                state.set_search_query(word.to_owned(), lang, true);
                assert!(state.search_completed, "{word}");
            }
        }
    }
}
