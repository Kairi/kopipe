//! An input reports no change while an input method is still composing text in it.
use super::*;
use gpui_kit::{Bounds, ElementInputHandler, component::input::InputState, test::TestInput};

fn compose(input: &Entity<InputState>, text: &str, w: &mut gpui_kit::Window, cx: &mut App) {
    let handler = ElementInputHandler::new(Bounds::default(), input.clone());
    TestInput::new(handler, w).compose_text(None, text, None, cx);
}

#[gpui_kit::test]
fn the_list_follows_each_key_of_an_input_method(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("composing-list");
    let store = Store::open_default().unwrap();
    for text in ["한국어 검색", "클립보드", "検索の設定", "中文輸入", "git log"] {
        record_test_clip(&store, text);
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.run_until_parked();
    let input = view.read_with(cx, |state, _| state.search_input.clone());
    for (steps, found) in [
        (&["ㄱ", "거", "검", "검ㅅ", "검새", "검색"][..], "한국어 검색"),
        (&["ㅋ", "ㅋㄹ"], "클립보드"),
        (&["けｎ", "けん", "けんｓ", "けんさ", "けんさｋ", "けんさく", "検索"], "検索の設定"),
        // 鐘 is the first guess of the input method. It becomes 中 when 文 follows.
        (&["ㄓㄨ", "ㄓㄨㄥ", "鐘", "鐘ㄨ", "中文"], "中文輸入"),
        // Pinyin input methods separate the syllables, and letters that are none.
        (&["zhong", "zhong w", "zhong wen", "中文shu r", "中文输入"], "中文輸入"),
        (&["g i", "g i t", "gi't", "git"], "git log"),
    ] {
        for step in steps {
            interact(cx, win, |w, cx| compose(&input, step, w, cx));
            view.read_with(cx, |state, _| {
                let rows: Vec<_> = state.app.visible_history().iter().map(|item| item.text_content.clone().unwrap()).collect();
                assert_eq!(rows, [found], "{step}");
            });
        }
        // Escape in the input method takes the text back.
        interact(cx, win, |w, cx| compose(&input, "", w, cx));
        view.read_with(cx, |state, _| {
            assert_eq!(state.app.query, "");
            assert_eq!(state.app.visible_len(), 5);
        });
    }
    // The space before the composed text is one that someone typed.
    interact(cx, win, |w, cx| w.input("中文 ", cx));
    interact(cx, win, |w, cx| compose(&input, "shu r", w, cx));
    view.read_with(cx, |state, _| {
        assert_eq!(state.app.query, "中文 shur");
        assert_eq!(state.app.visible_len(), 1);
    });
    // The list follows a conversion in Japanese, but not the first guess of a Zhuyin input method.
    for (step, query) in [
        ("けんさく", "中文 けんさく"),
        ("検索", "中文 検索"),
        ("ㄓㄨ", "中文 ㄓㄨ"),
        ("ㄓㄨㄥ", "中文 ㄓㄨㄥ"),
        ("鐘", "中文 ㄓㄨㄥ"),
        ("鐘ㄨ", "中文 鐘ㄨ"),
        // Backspace
        ("鐘", "中文 鐘"),
        ("ㄓㄨㄥ", "中文 ㄓㄨㄥ"),
        ("鐘", "中文 ㄓㄨㄥ"),
    ] {
        interact(cx, win, |w, cx| compose(&input, step, w, cx));
        view.read_with(cx, |state, _| assert_eq!(state.app.query, query));
    }
    interact(cx, win, |w, cx| w.input("鐘", cx));
    view.read_with(cx, |state, _| assert_eq!(state.app.query, "中文 鐘"));
}

#[gpui_kit::test]
fn the_other_search_fields_follow_too(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("composing-fields");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "first\n한국어 검색");
    record_test_clip(&store, "클립보드");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.press("ctrl-shift-p", cx));
    let input = view.read_with(cx, |state, _| state.command_palette.as_ref().unwrap().input.clone());
    interact(cx, win, |w, cx| compose(&input, "글ㄲ", w, cx));
    interact(cx, win, |w, cx| {
        let all = view.read(cx).build_palette_commands().len();
        let found = view.read(cx).filtered_palette_commands().len();
        assert!(found > 0 && found < all, "{found} of {all}");
        compose(&input, "", w, cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).command_palette.as_ref().unwrap().query, "");
        w.press("escape", cx);
    });

    interact(cx, win, |w, cx| {
        w.press("down", cx);
        w.press("ctrl-r", cx);
        w.press("/", cx);
    });
    let input = view.read_with(cx, |state, _| state.reader_view.as_ref().unwrap().search_input.clone());
    interact(cx, win, |w, cx| compose(&input, "검ㅅ", w, cx));
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().match_lines, [1]);
        compose(&input, "", w, cx);
        view.update(cx, |state, cx| state.close_reader_view(w, cx));
        w.press("ctrl-shift-a", cx);
        w.press("ctrl-shift-i", cx);
    });

    let input = view.read_with(cx, |state, _| state.insert_picker.as_ref().unwrap().input.clone());
    interact(cx, win, |w, cx| {
        assert!(w.try_find(("insert-row", 1usize)).is_some());
        compose(&input, "검ㅅ", w, cx);
    });
    interact(cx, win, |w, cx| {
        assert!(w.try_find(("insert-row", 0usize)).is_some());
        assert!(w.try_find(("insert-row", 1usize)).is_none());
        compose(&input, "", w, cx);
        w.press("escape", cx);
        w.press("escape", cx);
        w.press("ctrl-b", cx);
    });

    interact(cx, win, |w, cx| {
        w.input("Notes", cx);
        w.press("ctrl-shift-i", cx);
    });
    let input = view.read_with(cx, |state, cx| state.bundle_view.as_ref().unwrap().read(cx).search.clone());
    interact(cx, win, |w, cx| compose(&input, "없ㅇ", w, cx));
    interact(cx, win, |w, cx| {
        assert!(w.try_find("bundle-choose").is_none());
        // The bundle has the other copy already.
        compose(&input, "클리", w, cx);
    });
    interact(cx, win, |w, _| assert!(w.try_find("bundle-choose").is_some()));
}

#[gpui_kit::test]
fn commands_have_words_in_each_interface_language(cx: &mut TestAppContext) {
    use crate::command_palette::PaletteCommandId as Id;
    let _env = TempKopipeEnv::new("palette-words");
    record_test_clip(&Store::open_default().unwrap(), "text");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.press("ctrl-shift-p", cx));
    type Matches = (&'static str, &'static [Id]);
    let words: [(&str, &[Matches]); 3] = [
        ("zh", &[
            ("shanchu", &[Id::DeleteSelected]),
            ("刪除", &[Id::DeleteSelected]),
            ("ㄕㄢㄔㄨˊ", &[Id::DeleteSelected]),
            ("貼上", &[Id::PasteSelected]),
            ("jietu", &[Id::GrabScreenText]),
            ("详情", &[Id::ToggleDetail]),
        ]),
        ("ko", &[
            ("삭제", &[Id::DeleteSelected]),
            ("삭ㅈ", &[Id::DeleteSelected]),
            ("tkrwp", &[Id::DeleteSelected]),
            ("환경설정", &[Id::OpenSettings]),
            ("캡처", &[Id::GrabScreenText]),
            ("암호", &[Id::NewSecret]),
        ]),
        // Characters that the languages share must not add commands here.
        ("ja", &[("ヘルプ", &[Id::OpenKeyboardGuide]), ("jietu", &[])]),
    ];
    for (language, words) in words {
        for (word, commands) in words {
            view.update(cx, |state, _| {
                state.app.config.ui.language = language.into();
                state.command_palette.as_mut().unwrap().query = (*word).into();
                let found: Vec<_> = state.filtered_palette_commands().iter().map(|command| command.id).collect();
                assert_eq!(found, *commands, "{language} {word}");
            });
        }
    }
}
