use super::*;

#[test]
fn width_changing_case_folds_before_another_character_keep_searchable_spans() {
    let matcher = KopipeMatcher::new("KK");
    assert_eq!(matcher.first_match_range("KK"), Some(0..6));
    assert_eq!(matcher.first_match_range("abc KK"), Some(4..6));
    assert_eq!(
        KopipeMatcher::new("K検索").first_match_range("🔎K検索"),
        Some(4..13)
    );
    assert_eq!(
        KopipeMatcher::new("ſeoul").first_match_range("Seoul"),
        Some(0..5)
    );
}

#[test]
fn ascii_matches_keep_literal_and_reverse_ime_priority() {
    let text = "hexxo HEllo hello";
    // Reverse spellings use candidate order, even if a lower-priority match is earlier.
    let reverse = KopipeMatcher::new("へっぉ");
    assert_eq!(reverse.find_match_ranges(text), vec![6..11, 12..17]);
    for len in [64, 65] {
        let padded = format!("{}{text}", ".".repeat(len - text.len()));
        assert_eq!(reverse.first_match_range(&padded), Some(len - 11..len - 6));
    }
    assert_eq!(reverse.first_match_range("hexxo"), Some(0..5));
    assert_eq!(reverse.first_match_range("hello へっぉ"), Some(6..15));
    assert_eq!(KopipeMatcher::new("inn").first_match_range("in"), None);
    assert_eq!(KopipeMatcher::new("si").first_match_range("shi"), None);
}

#[test]
fn case_insensitive_ranges_follow_the_original_utf8_boundaries() {
    // K shrinks and İ expands when lowercased. Together they also move later matches.
    let text = "Kİ HEllO 𐐀 hello";
    for matcher in [
        KopipeMatcher::with_romaji("hello", false),
        KopipeMatcher::new("へっぉ"),
    ] {
        assert_eq!(matcher.find_match_ranges(text), vec![6..11, 17..22]);
    }
    let plain = |query: &str, text: &str| {
        KopipeMatcher::with_romaji(query, false).first_match_range(text)
    };
    assert_eq!(plain("i", "İ"), None);
    assert_eq!(plain("i\u{307}", "İ"), Some(0..2));
    assert_eq!(plain("σ", "ΟΣ"), Some(2..4));
    assert_eq!(plain("k", "K"), Some(0..3));
    assert_eq!(plain("K", "k"), Some(0..1));
}

#[test]
fn first_match_uses_text_order_and_respects_filters_and_romaji() {
    let text = "🗒 検索 error error";
    let matched = KopipeMatcher::new("app:zed error kensaku")
        .first_match_range(text)
        .unwrap();
    assert_eq!(&text[matched], "検索");
    assert!(KopipeMatcher::new("app:zed").first_match_range(text).is_none());
    assert!(KopipeMatcher::with_romaji("kensaku", false).first_match_range(text).is_none());
    let reverse = KopipeMatcher::new("へっぉ").first_match_range("🗒 hello").unwrap();
    assert_eq!(&"🗒 hello"[reverse], "hello");
}

#[test]
fn romaji_matches_japanese_kanji_and_kana() {
    let cases = [
        ("nihongo", "日本語のテスト"),
        ("nihonngo", "日本語のテスト"),
        ("nihonn", "日本語のテスト"),
        ("niho", "日本語のテスト"),
        ("kensaku", "検索機能を実装する"),
        ("kennsaku", "検索機能を実装する"),
        ("kannji", "漢字を検索する"),
        ("kanji", "漢字を検索する"),
        ("shinnbunn", "新聞を読む"),
        ("kinyou", "金曜の打ち合わせ"),
        ("kinyoubi", "金曜日の打ち合わせ"),
        ("honyaku", "翻訳を確認"),
        ("konyakusya", "婚約者に連絡"),
        ("nyuuryoku", "入力の確認"),
        ("rireki", "クリップボード履歴"),
        ("kurippu", "クリップボード履歴"),
        ("shuuseipacchi", "修正パッチを適用"),
        ("toukyou", "東京タワー"),
        // Kunrei-shiki & direct Hiragana/Katakana romaji matching
        ("sosite", "そして次のステップへ"),
        ("soshite", "そして次のステップへ"),
        ("sosit", "そして次のステップへ"),
        ("sosi", "そして次のステップへ"),
        ("arigatou", "ありがとうございます"),
        ("yokatta", "よかったですね"),
        ("tyotto", "ちょっと待って"),
        ("chotto", "ちょっと待って"),
        ("tukau", "つかう方法"),
        ("tukau", "使う方法"),
        ("tizu", "地図を開く"),
        ("zikan", "時間を確認"),
        ("syasin", "写真を保存"),
        ("hutuu", "普通のテキスト"),
        ("ko-hi-", "おいしいコーヒー"),
        ("situmon", "質問があります"),
    ];
    for (query, text) in cases {
        let matcher = KopipeMatcher::new(query);
        assert!(
            matcher.matches_text(text),
            "expected romaji query '{query}' to match '{text}'"
        );
        let ranges = matcher.find_match_ranges(text);
        assert!(
            !ranges.is_empty(),
            "expected non-empty match ranges for '{query}' in '{text}'"
        );
    }

    // Verify exact UTF-8 slice for `sosite` -> `そして`
    let m = KopipeMatcher::new("sosite");
    let text = "あれから、そして次へ";
    let ranges = m.find_match_ranges(text);
    assert_eq!(ranges.len(), 1);
    assert_eq!(&text[ranges[0].clone()], "そして");

    // Literal text further on does not hide the other spelling
    let text = "指示は side の下";
    let ranges = KopipeMatcher::new("si").find_match_ranges(text);
    assert_eq!(ranges.into_iter().map(|range| &text[range]).collect::<Vec<_>>(), ["指示", "si", "下"]);
    let marks = |query, text: &'static str| -> Vec<&str> {
        KopipeMatcher::new(query).find_match_ranges(text).into_iter().map(|range| &text[range]).collect()
    };
    assert_eq!(marks("の", "node と not の設定"), ["の"]);
    assert_eq!(marks("へっぉ", "hello の設定"), ["hello"]);
    assert_eq!(marks("１２がつ", "12月の予定、１２月の会議"), ["12月", "１２月"]);
}

#[test]
fn yomigana_matches_japanese_kanji_and_mixed_queries() {
    let cases = [
        // Basic yomigana (Hiragana, Katakana, Halfwidth Katakana)
        ("ほぞん", "保存"),
        ("ほぞん", "写真を保存する"),
        ("ほぞん", "上書き保存"),
        ("ホゾン", "保存"),
        ("ﾎｿﾞﾝ", "保存"),
        // Incremental prefix typing
        ("ほ", "保存"),
        ("ほぞ", "保存"),
        ("けんさ", "検索機能を実装する"),
        ("にほん", "日本語のテスト"),
        ("しゃし", "写真を保存"),
        // Common vocabulary & compounds
        ("けんさく", "検索機能を実装する"),
        ("にほんご", "日本語のテスト"),
        ("にっぽんご", "日本語のテスト"),
        ("りれき", "クリップボード履歴"),
        ("かんじ", "漢字を検索する"),
        ("しゃしん", "写真を保存"),
        ("しんぶん", "新聞を読む"),
        ("とうきょう", "東京タワー"),
        ("おおさか", "大阪城"),
        ("しゅうせい", "修正パッチを適用"),
        ("つかう", "使う方法"),
        ("つかいかた", "使い方ガイド"),
        ("せってい", "設定を開く"),
        ("さくじょ", "削除する"),
        ("へんしゅう", "編集モード"),
        ("かくにん", "確認してください"),
        ("ぎじろく", "議事録を共有"),
        ("はりつけ", "貼り付け"),
        // Sokuon (っ) compounds
        ("いっしょ", "一緒に作業"),
        ("いっち", "一致する項目"),
        ("しゅっぱつ", "出発時刻"),
        ("しゅうせいぱっち", "修正パッチ"),
        // Syllabic nasal ん before vowels/y and n-row
        ("ほんや", "本屋に行く"),
        ("れんあい", "恋愛小説"),
        ("てんいん", "店員に聞く"),
        ("かんい", "簡易モード"),
        ("きんようび", "金曜日の会議"),
        ("あんない", "案内メール"),
        ("ぼたんゆき", "ボタン雪"),
        // Irregular / jukujikun / noma / づ / ぢ
        ("きょう", "今日の予定"),
        ("あした", "明日の会議"),
        ("きのう", "昨日のメモ"),
        ("ともだち", "友達に送る"),
        ("みずきなな", "水樹奈々"),
        ("つづく", "続く処理"),
        ("はなぢ", "鼻血が出た"),
        // Mixed Kanji/ASCII/Katakana + yomigana queries
        ("ほぞんする", "保存する"),
        ("写真をほぞん", "写真を保存する"),
        ("保存ほうほう", "保存方法を確認"),
        ("ほぞん.txt", "保存.txt"),
        ("rustでほぞん", "Rustで保存"),
        ("でーたほぞん", "データ保存"),
        ("ふぁいるほぞん", "ファイル保存"),
        ("Kほぞん", "🔎K保存"),
        // Multi-term yomigana
        ("ほぞん けんさく", "検索結果を保存する"),
    ];
    for (query, text) in cases {
        let matcher = KopipeMatcher::new(query);
        assert!(
            matcher.matches_text(text),
            "expected yomigana query '{query}' to match '{text}'"
        );
        let ranges = matcher.find_match_ranges(text);
        assert!(
            !ranges.is_empty(),
            "expected non-empty match ranges for '{query}' in '{text}'"
        );
    }

    // Exact highlight ranges and text-order preservation across Kanji + Kana
    let m = KopipeMatcher::new("ほぞん");
    let text = "保存とほぞんとホゾン";
    let slices: Vec<&str> = m
        .find_match_ranges(text)
        .into_iter()
        .map(|r| &text[r])
        .collect();
    assert_eq!(slices, vec!["保存", "ほぞん", "ホゾン"]);

    let rev_text = "ほぞんと保存";
    let rev_slices: Vec<&str> = m
        .find_match_ranges(rev_text)
        .into_iter()
        .map(|r| &rev_text[r])
        .collect();
    assert_eq!(rev_slices, vec!["ほぞん", "保存"]);

    // Pure-kana yomigana prefers Japanese Kanji/Kana over ASCII spelling
    let mixed_ascii = "hozon 保存";
    let first = m.first_match_range(mixed_ascii).unwrap();
    assert_eq!(&mixed_ascii[first], "保存");

    let mixed_kana = "hozon ほぞん";
    let first = m.first_match_range(mixed_kana).unwrap();
    assert_eq!(&mixed_kana[first], "ほぞん");

    // Reject partial-kana false positives, Chinese Pinyin bleed, and romaji=false
    assert!(!KopipeMatcher::new("かん").matches_text("蟹"));
    assert!(!KopipeMatcher::new("かん").matches_text("かに"));
    assert!(!KopipeMatcher::new("ほぞん").matches_text("ほぞに"));
    assert!(!KopipeMatcher::new("せっ").matches_text("説明"));
    assert!(!KopipeMatcher::new("おおさか").matches_text("東京タワー"));
    assert!(!KopipeMatcher::new("めい").matches_text("美しい"));
    assert!(!KopipeMatcher::with_romaji("ほぞん", false).matches_text("保存"));
    assert!(KopipeMatcher::with_romaji("ほぞん", false).matches_text("ホゾン"));
}

#[test]
fn pinyin_matches_chinese_hanzi() {
    let cases = [
        ("zhongwen", "中文搜索测试"),
        ("zw", "中文搜索测试"),
        ("sousuo", "中文搜索测试"),
        ("jiantieban", "剪贴板管理器"),
        ("jianqieban", "剪切板管理器"),
        ("beijing", "北京欢迎你"),
        ("zhg", "中国"),
        ("tiaozheng", "調整大小"),
    ];
    for (query, text) in cases {
        let matcher = KopipeMatcher::new(query);
        assert!(
            matcher.matches_text(text),
            "expected pinyin query '{query}' to match '{text}'"
        );
    }
}

#[test]
fn only_separated_pinyin_is_joined() {
    for (composing, joined) in [
        ("zh o", "zho"),
        ("zhong w e", "zhongwe"),
        ("中文shu ru", "中文shuru"),
        ("xi '", "xi"),
        ("xi ' an", "xian"),
        ("g i t", "git"),
        ("gi't", "git"),
        ("j son", "json"),
        ("i P hon e", "iPhone"),
        ("main ta i n", "maintain"),
        ("xi ton", "xiton"),
        ("er zi", "erzi"),
        // Someone has picked 西 already
        ("西' an", "西an"),
        ("lu\u{2006}xing", "luxing"),
    ] {
        assert_eq!(join_pinyin(composing), joined);
    }
    for words in ["ice cream", "main menu", "sign in", "New York", "Hong Kong", "vitamin C", "検索 設定", "けんさく せってい", "검색 어"] {
        assert_eq!(join_pinyin(words), words);
    }
}

#[test]
fn chinese_matches_what_is_typed_so_far() {
    let cases = [
        ("剪贴板", "剪貼板管理"),
        ("剪貼板", "剪贴板管理器"),
        ("設定", "设定完成"),
        ("历史记录", "歷史記錄"),
        // Regions use different characters here
        ("账号", "帳號設定"),
        ("计划", "計畫表"),
        ("計劃", "计划表"),
        ("随着", "隨著時間"),
        ("坐标", "座標"),
        // Pinyin as input methods show and write it
        ("xi'an", "西安市"),
        ("lüse", "绿色主题"),
        ("celue", "安全策略"),
        ("celve", "安全策略"),
        ("zhongguo1", "中国１号"),
        ("xi-an", "西－安"),
        ("安全celue", "安全策略"),
        ("策lue", "安全策略"),
        ("aicelue2025.md", "ＡＩ策略2025.md"),
        // Zhuyin before the conversion, incomplete, and partly converted
        ("ㄙㄡㄙㄨㄛˇ", "中文搜索测试"),
        ("ㄓㄨㄥㄨ", "中文輸入"),
        ("中ㄨㄣ", "中文輸入"),
        ("git儲ㄘㄨㄣ", "Git儲存庫"),
        // The input method has picked another character with the same sound so far
        ("近ㄓ", "進展"),
        ("所非ㄧㄚ", "索菲亞"),
        ("ㄐㄧㄢˇㄊㄧㄝㄅㄨˋ", "剪貼簿"),
        ("ㄉㄧㄢˋㄋㄠˇ", "電腦"),
        ("ㄒㄩㄣˊ", "搜尋"),
        ("ㄕˋ", "是"),
        ("ㄌㄩˋㄙㄜˋ", "綠色"),
        ("ㄊㄧㄠˊㄓㄥˇ", "調整"),
        ("ㄊㄨㄛㄧˋ", "拖曳"),
        ("ㄕㄜˊㄇㄛ˙", "什麼"),
        ("ㄅㄆ", "注音ㄅㄆㄇ"),
        // The same keys without an input method. The space bar is the first tone.
        ("5j/ jp6", "中文輸入"),
        ("5j/ j", "中文輸入"),
        ("ru03wu, 1j4", "剪貼簿"),
        ("u4n7", "意思"),
    ];
    for (query, text) in cases {
        let matcher = KopipeMatcher::new(query);
        assert!(matcher.matches_text(text), "expected '{query}' to match '{text}'");
        assert!(!matcher.find_match_ranges(text).is_empty(), "expected a range for '{query}' in '{text}'");
    }
    let text = "選擇中文輸入";
    assert_eq!(&text[KopipeMatcher::new("5j/ jp6").first_match_range(text).unwrap()], "中文");
    for (query, text) in [
        // Other words in Japanese
        ("机", "機能"),
        ("現像", "現象"),
        ("ㄓㄨㄥㄨㄣˊ", "中間"),
        ("近ㄓ", "近代"),
        ("近", "進展"),
        // One syllable of Zhuyin keys is too short: ㄩㄣˋ and ㄅㄢ
        ("mp4", "運動"),
        ("10", "班"),
        // So are three keys, or the start of a longer text
        ("m4a", "域名"),
        ("5 1", "识别"),
        ("vm u", "需要"),
        // An English word does not lose its apostrophe
        ("'", "中文"),
        ("i'm", "いま"),
        ("'a", "暗号化"),
        ("he's", "合适"),
        // Nor does it match with the ü of pinyin
        ("value", "Valve の設定"),
        ("clue", "安全策略"),
        ("nu", "女生"),
    ] {
        assert!(!KopipeMatcher::new(query).matches_text(text), "'{query}' must not match '{text}'");
    }
    assert!(KopipeMatcher::with_romaji("剪贴板", false).matches_text("剪貼板"));
    assert!(!KopipeMatcher::with_romaji("ㄓㄨㄥㄨㄣˊ", false).matches_text("中文"));
}

#[test]
fn korean_matches_what_is_typed_so_far() {
    let nfd = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}";
    let find = |query: &str, text: &str| {
        KopipeMatcher::with_romaji(query, false).first_match_range(text).map(|range| text[range].to_string())
    };
    for (query, text, found) in [
        // An input method completes a syllable only when the next one starts
        ("거", "한국어 검색", "검"),
        ("검ㅅ", "한국어 검색", "검색"),
        ("검새", "한국어 검색", "검색"),
        ("한", "하나", "하나"),
        ("클립볻", "클립보드", "클립보드"),
        ("값ㅇ", "값있는", "값있"),
        // First consonants. ㄳ is what ㄱ and ㅅ look like while composing.
        ("ㄱㅅ", "한국어 검색", "검색"),
        ("ㄳ", "한국어 검색", "검색"),
        ("ㅋㄹㅂㄷ", "클립보드 관리자", "클립보드"),
        ("클립보드관리자", "클립보드 관리자", "클립보드 관리자"),
        ("Git저장", "git 저장소", "git 저장"),
        // File names from a Mac
        ("한글", nfd, nfd),
        (nfd, "한글 문서", "한글"),
    ] {
        assert_eq!(find(query, text).as_deref(), Some(found), "'{query}' in '{text}'");
    }
    for (query, text) in [("검색", "검사"), ("검ㅅ", "검토"), ("ㄱㅅ", "관리자"), ("거", "고"), ("각", "가다")] {
        assert_eq!(find(query, text), None, "'{query}' in '{text}'");
    }
}

#[test]
fn latin_letters_match_korean_hangul() {
    let cases = [
        // Keys without the Korean input method
        ("rjator", "한국어 검색"),
        ("rjato", "한국어 검색"),
        ("Rkaqkr", "깜박임"),
        ("gitwjwkdth", "Git저장소"),
        // Official romanization
        ("hangugeo", "한국어 검색 테스트"),
        ("hangukeo", "한국어 검색 테스트"),
        ("geomsa", "한국어 검색 테스트"),
        ("annyeong", "안녕하세요 반갑습니다"),
        ("seoul", "서울특별시"),
        ("keullipbodeu", "클립보드 관리자"),
        ("hapdeok", "합덕"),
        ("wolgot", "월곶"),
        ("beotkkot", "벚꽃"),
        ("daegwallyeong", "대관령"),
        ("baengma", "백마"),
        ("jongno", "종로"),
        ("wangsimni", "왕십리"),
        ("byeollae", "별내"),
        ("silla", "신라"),
        ("haedoji", "해돋이"),
        ("gachi", "같이"),
        ("joko", "좋고"),
        ("jok", "좋고"),
        ("manta", "많다"),
        ("silta", "싫다"),
        ("nota", "놓다"),
        ("japyeo", "잡혀"),
        ("nachi", "낳지"),
        ("mukho", "묵호"),
        ("jiphyeonjeon", "집현전"),
        ("gamsahamnida", "감사합니다"),
        ("mongnok", "목록"),
        ("ilgi", "읽기 전용"),
        ("anjaseo", "앉아서"),
        // Other common spellings
        ("gumsaek", "한국어 검색"),
        ("kimchi", "김치찌개"),
        ("busan", "부산"),
        ("pusan", "부산"),
        ("manhi", "많이"),
        ("eobseoyo", "없어요"),
        ("silheoyo", "싫어요"),
        ("gwaenchanha", "괜찮아요"),
        // Before a vowel, the last letter sounds different
        ("pair", "파일을"),
        ("guji", "굳이"),
    ];
    for (query, text) in cases {
        let matcher = KopipeMatcher::new(query);
        assert!(matcher.matches_text(text), "expected '{query}' to match '{text}'");
        assert!(!KopipeMatcher::with_romaji(query, false).matches_text(text));
    }
    // The n is part of 니.
    let text = "감사합니다";
    assert_eq!(&text[KopipeMatcher::new("gamsahamn").first_match_range(text).unwrap()], "감사합니");
    for (query, text) in [
        ("run", "다른 이름"),
        ("go", "해"),
        ("port", "폴더"),
        ("pair", "파일 선택"),
        ("hash", "선택하세요"),
        ("char", "잘못된"),
        ("busan", "서울특별시"),
        ("rjator", "검사"),
    ] {
        assert!(!KopipeMatcher::new(query).matches_text(text), "'{query}' must not match '{text}'");
    }
}

#[test]
fn repeated_korean_syllables_do_not_take_forever() {
    // With two ways to read the same letters, the time doubles with every syllable.
    for syllable in ('가'..='힣').filter(|ch| (*ch as u32 - 0xAC00) % 588 < 28) {
        let text = syllable.to_string().repeat(40);
        let letters = &hangul::latin(&text)[1];
        let letters = &letters[..letters.len().min(60)];
        assert!(KopipeMatcher::new(letters).matches_text(&text), "{letters}");
        assert!(!KopipeMatcher::new(&format!("{letters}x")).matches_text(&text), "{letters}");
    }
}

#[test]
fn repeated_chinese_syllables_do_not_take_forever() {
    for (syllable, ch) in [("a", "啊"), ("h", "哈"), ("ha", "哈"), ("ｈ", "行")] {
        let (typed, text) = (syllable.repeat(30), ch.repeat(30));
        assert_eq!(KopipeMatcher::new(&typed).first_match_range(&text), Some(0..text.len()), "{typed}");
        assert!(!KopipeMatcher::new(&format!("{typed}q")).matches_text(&text), "{typed}");
    }
    assert!(!KopipeMatcher::new("aaaaaa").matches_text("啊 aaaa"));
    for (query, text) in [("niubi666666", "牛逼666666"), ("哈哈哈哈哈xiao", "哈哈哈哈哈笑死"), ("100000nin", "100000人")] {
        assert!(KopipeMatcher::new(query).matches_text(text), "{query}");
    }
}

#[test]
fn a_long_pasted_query_finds_itself() {
    for (part, end) in [("kopipe", "."), ("ㅋ", "ㅎ")] {
        let token = part.repeat(20_000) + end;
        let text = format!("日本語 {}{token}", part.repeat(100_000));
        assert_eq!(KopipeMatcher::new(&token).first_match_range(&text), Some(text.len() - token.len()..text.len()));
    }
}

#[test]
fn unfinished_kana_match_like_the_letters_typed_for_them() {
    for (query, text) in [
        ("ｋ", "検索機能"),
        ("けんｓ", "検索機能"),
        ("けんさｋ", "検索機能"),
        ("けんさk", "検索機能"),
        ("けんさｋ", "けんさくする"),
        ("けっｋ", "結果を見る"),
        ("ほんｙ", "翻訳する"),
        ("写真をほｚ", "写真を保存する"),
        ("しｚ", "指示を出す"),
        ("いっｔｙ", "一直線"),
        ("ｓｙ", "主役"),
        ("３じｈ", "３時半から"),
        ("だい１ｋ", "第1回"),
        ("１５ｈ", "15分後"),
        ("１２がつ", "12月の会議"),
        ("第１回お知らせ", "第1回お知らせ"),
        ("ＡＩのほん", "AIの本"),
        ("がめんＡ", "画面Ａを開く"),
        ("お嬢様ｇ", "お嬢様学校"),
    ] {
        assert!(KopipeMatcher::new(query).matches_text(text), "expected '{query}' to match '{text}'");
    }
    assert!(!KopipeMatcher::new("けんさｔ").matches_text("検索機能"));
}

#[test]
fn ime_nn_normalization_does_not_false_match_english_words() {
    assert!(!KopipeMatcher::new("inn").matches_text("in the box"));
    assert!(KopipeMatcher::new("connect").matches_text("connect to server"));
    assert!(KopipeMatcher::new("pinned").matches_text("Pinned item"));
}

#[test]
fn matches_english_case_insensitively_and_multi_term() {
    let matcher = KopipeMatcher::new("atuin sync");
    assert!(matcher.matches_text("Atuin-inspired Sync architecture"));
    assert!(!matcher.matches_text("Atuin only"));
}

#[test]
fn rejects_non_matching_romaji() {
    let matcher = KopipeMatcher::new("osaka");
    assert!(!matcher.matches_text("東京タワー"));
    assert!(!KopipeMatcher::new("busan").matches_text("서울특별시"));
}

#[test]
fn filters_by_character_length_syntax() {
    let long_only = KopipeMatcher::new("len:>10 rust");
    assert!(long_only.matches_text("rust clipboard manager"));
    assert!(!long_only.matches_text("rust cli"));

    let short_only = KopipeMatcher::new("len:<=5");
    assert!(short_only.matches_text("hello"));
    assert!(!short_only.matches_text("hello world"));
}

#[test]
fn filters_by_host_syntax_case_insensitively_and_combines_with_terms() {
    let field = |hostname: &'static str, app: &'static str, text: &'static str| HistoryFields {
        text_content: Some(text),
        link_title: None,
        link_description: None,
        source_app: Some(app),
        source_title: None,
        hostname,
        kind: ContentKind::Text,
        use_count: 1,
        last_used_at_ms: 1_700_000_000_000,
        pinned: false,
    };

    let omarchy = field("omarchy", "foot", "cargo test --workspace");
    let omatop = field("Omatop-Laptop", "ghostty", "cargo test --workspace");

    let only_omarchy = KopipeMatcher::new("host:omarchy");
    assert!(!only_omarchy.is_empty());
    assert!(only_omarchy.matches_fields(omarchy));
    assert!(!only_omarchy.matches_fields(omatop));
    assert!(only_omarchy.first_match_range("omarchy").is_none());

    let combined = KopipeMatcher::new("host:omatop app:ghostty cargo");
    assert!(combined.matches_fields(omatop));
    assert!(!combined.matches_fields(omarchy));

    // Partial prefix `host:` with no value does not panic or filter out items accidentally.
    let empty_host = KopipeMatcher::new("host:");
    assert!(!empty_host.is_empty());
    assert!(!empty_host.matches_fields(omarchy));
}

#[test]
fn hiragana_and_katakana_find_each_other() {
    for romaji in [true, false] {
        let find = |query, text| KopipeMatcher::with_romaji(query, romaji).find_match_ranges(text);
        assert_eq!(find("すまほ", "新しいスマホ、すまほ"), vec![9..18, 21..30]);
        assert_eq!(find("スマホ", "すまほとスマホ"), vec![0..9, 12..21]);
        assert_eq!(find("でーた移行", "データ移行"), vec![0..15]);
        assert_eq!(find("ゔぃ", "ヴィ"), vec![0..6]);
        assert!(find("すまほ", "スマート").is_empty());
        // A folded match keeps its place after characters that change width.
        assert_eq!(find("すまほ", "İスマホ"), vec![2..11]);
    }
}

#[test]
fn respects_romaji_search_disabled_flag() {
    let plain = KopipeMatcher::with_romaji("kensaku", false);
    assert!(!plain.matches_text("検索機能を実装する"));
    assert!(plain.matches_text("Kensaku engine"));
}

#[test]
fn reverse_kana_query_matches_english_text() {
    let cases = [
        ("ふぃね", "Everything is fine"),
        ("フィネ", "Everything is fine"),
        ("へっぉ", "Hello, world!"),
        ("ヘッォ", "Hello, world!"),
        ("あっｐぇ", "Apple Silicon"),
        ("ごおｇぇ", "https://google.com"),
        ("かｒご", "cargo test --workspace"),
        ("こぴぺ", "kopipe clipboard manager"),
        ("ぎｔふｂ", "https://github.com/Kairi/kopipe"),
        ("でｐぉｙ", "deploy to production"),
        ("てｓｔ", "Run unit tests"),
        ("るｓｔ", "Written in Rust"),
        ("ちぇｃｋ", "cargo check"),
        ("しぇっｌ", "shell history"),
    ];
    for (query, text) in cases {
        let matcher = KopipeMatcher::new(query);
        assert!(
            matcher.matches_text(text),
            "expected reverse-kana query '{query}' to match '{text}'"
        );
    }
    assert!(!KopipeMatcher::new("ふぃね").matches_text("hello world"));
    assert!(!KopipeMatcher::with_romaji("ふぃね", false).matches_text("fine"));
}

#[test]
fn one_letter_is_not_converted_back_to_latin() {
    for query in ["ㄱ", "ㅁ", "あ", "啊"] {
        assert!(!KopipeMatcher::new(query).matches_text("omarchy"), "'{query}'");
    }
    assert!(KopipeMatcher::new("ａ").matches_text("omarchy"));
}

#[test]
fn reverse_korean_and_chinese_queries_match_english_text() {
    // Korean 2-Beolsik QWERTY IME-on typos -> English
    let ko_qwerty_cases = [
        ("ㅗ디ㅣㅐ", "Hello, world!"),
        ("랴ㅜㄷ", "Everything is fine"),
        ("햣ㅗㅕㅠ", "https://github.com/Kairi/kopipe"),
        ("견ㅅ", "Written in Rust"),
        ("ㅊㅁㄱ해", "cargo test --workspace"),
        ("ㅇ데ㅣㅐㅛ", "deploy to production"),
        ("해ㅐ히ㄷ", "https://google.com"),
        ("ㅁㅔㅔㅣㄷ", "Apple Silicon"),
        ("ㅅㄷㄴㅅ", "Run unit tests"),
        ("ㅏㅐㅔㅑㅔㄷ", "kopipe clipboard manager"),
        // Korean Hangul -> Revised Romanization English text
        ("서울", "Welcome to Seoul"),
        ("한글", "Hangeul support"),
    ];
    for (query, text) in ko_qwerty_cases {
        let matcher = KopipeMatcher::new(query);
        assert!(
            matcher.matches_text(text),
            "expected reverse-Korean query '{query}' to match '{text}'"
        );
    }

    // Chinese Hanzi -> Pinyin & mixed Hanzi+Latin IME-on typos -> English
    let zh_cases = [
        ("北京", "Beijing 2026"),
        ("上海", "Shanghai office"),
        ("中文", "Zhongwen search"),
        ("和llo", "Hello, world!"),
        ("git胡b", "https://github.com/Kairi/kopipe"),
        ("润", "run cargo test"),
        ("品", "pin clipboard item"),
        // Taiwan Bopomofo/Zhuyin QWERTY IME-on typos -> English
        ("ㄘㄍㄠㄠㄟ", "Hello, world!"),
        ("ㄑㄛㄙㄍ", "Everything is fine"),
        ("ㄕㄛㄔㄘㄧㄖ", "https://github.com/Kairi/kopipe"),
        ("ㄐㄧㄋㄔ", "Written in Rust"),
    ];
    for (query, text) in zh_cases {
        let matcher = KopipeMatcher::new(query);
        assert!(
            matcher.matches_text(text),
            "expected reverse-Chinese query '{query}' to match '{text}'"
        );
    }

    assert!(!KopipeMatcher::new("ㅗ디ㅣㅐ").matches_text("cargo test"));
    assert!(!KopipeMatcher::new("北京").matches_text("Tokyo"));
    assert!(!KopipeMatcher::with_romaji("ㅗ디ㅣㅐ", false).matches_text("hello"));
}

#[test]
fn date_filters_follow_the_local_day() {
    const HOUR: i64 = 3_600_000;
    // 2026-12-20 08:00 in Tokyo is 2026-12-19 23:00 UTC.
    let morning = 1_797_721_200_000;
    let start = parse_ymd_ms("2026-12-20", false, 9 * HOUR).unwrap();
    let end = parse_ymd_ms("2026-12-20", true, 9 * HOUR).unwrap();
    assert_eq!(start, morning - 8 * HOUR);
    assert_eq!(end, start + 24 * HOUR - 1);
}

#[test]
fn supports_date_range_and_dir_filters() {
    let dec20 = parse_ymd_ms("2026-12-20", false, 0).unwrap();
    let dec22 = parse_ymd_ms("2026-12-22", false, 0).unwrap();

    let after_m = KopipeMatcher::new("after:2026-12-21");
    assert!(!after_m.matches_timestamp(Some(dec20)));
    assert!(after_m.matches_timestamp(Some(dec22)));

    let before_m = KopipeMatcher::new("before:2026-12-20");
    assert!(before_m.matches_timestamp(Some(dec20)));
    assert!(!before_m.matches_timestamp(Some(dec22)));

    let shell_m = KopipeMatcher::new("dir:kopipe cargo");
    assert!(shell_m.matches_shell_entry(
        "cargo test",
        "zsh",
        Some("/home/kairi/kopipe"),
        Some(dec22),
    ));
    assert!(!shell_m.matches_shell_entry(
        "cargo test",
        "zsh",
        Some("/home/kairi/other"),
        Some(dec22),
    ));
    assert!(!shell_m.matches_shell_entry("cargo test", "zsh", None, Some(dec22)));
    // The popup writes a folder with spaces this way.
    assert!(KopipeMatcher::new("dir:myproject").matches_dir(Some("/srv/my project")));
}

#[test]
fn today_is_a_calendar_day() {
    let day = |d| crate::snippet::local_day_bounds_ms(2026, 12, d).unwrap();
    // One hour after midnight, 23:59 of the day before is within 24h but is not today.
    let now = day(20).0 + 3_600_000;
    assert_eq!(named_day_ms("today", now, false), Some(day(20).0));
    assert_eq!(named_day_ms("yesterday", now, false), Some(day(19).0));
    assert_eq!(named_day_ms("yesterday", now, true), Some(day(19).1));
    assert_eq!(named_day_ms("24h", now, false), None);
}
