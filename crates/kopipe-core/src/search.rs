use crate::model::HistoryItem;
use ib_matcher::matcher::{IbMatcher, PinyinMatchConfig, RomajiMatchConfig};
use ib_matcher::pinyin::{PinyinData, PinyinNotation};
use std::sync::LazyLock;

static PINYIN_DATA: LazyLock<PinyinData> = LazyLock::new(|| PinyinData::new(PinyinNotation::Ascii));

static ROMAJI_CONFIG: LazyLock<RomajiMatchConfig<'static>> = LazyLock::new(|| {
    RomajiMatchConfig::builder()
        .case_insensitive(true)
        .partial_word(true)
        .allow_partial_pattern(true)
        .build()
});

static PINYIN_CONFIG: LazyLock<PinyinMatchConfig<'static>> = LazyLock::new(|| {
    PinyinMatchConfig::builder(PinyinNotation::Ascii | PinyinNotation::AsciiFirstLetter)
        .case_insensitive(true)
        .build()
});

/// Pre-warm the embedded Japanese romaji & Chinese pinyin dictionaries (e.g. on background thread at startup).
pub fn warm_romaji_dictionary() {
    let _ = &*ROMAJI_CONFIG;
    let _ = &*PINYIN_CONFIG;
    let _ = &*PINYIN_DATA;
}

struct TermQuery<'a> {
    raw_lower: String,
    romaji: bool,
    matcher: Option<IbMatcher<'a>>,
    ime_nn_alt: Option<String>,
    reverse_romaji: Vec<String>,
}

impl<'a> TermQuery<'a> {
    fn new(term: &'a str, romaji: bool) -> Self {
        let (matcher, ime_nn_alt, reverse_romaji) = if romaji {
            (
                Some(Self::build_matcher(term)),
                normalize_japanese_ime_nn(term),
                reverse_cjk_to_latin_candidates(term),
            )
        } else {
            (None, None, Vec::new())
        };
        Self {
            raw_lower: term.to_lowercase(),
            romaji,
            matcher,
            ime_nn_alt,
            reverse_romaji,
        }
    }

    fn build_matcher(pattern: &str) -> IbMatcher<'_> {
        IbMatcher::builder(pattern)
            .romaji(ROMAJI_CONFIG.shallow_clone())
            .pinyin(PINYIN_CONFIG.shallow_clone())
            .is_pattern_partial(true)
            .build()
    }

    fn is_match(&self, haystack: &str) -> bool {
        if !self.romaji {
            return haystack.to_lowercase().contains(&self.raw_lower);
        }
        if let Some(m) = self.matcher.as_ref()
            && m.is_match(haystack)
        {
            return true;
        }
        if let Some(alt) = self.ime_nn_alt.as_deref()
            && haystack.chars().any(|c| !c.is_ascii())
            && Self::build_matcher(alt).is_match(haystack)
        {
            return true;
        }
        if contains_hangul(haystack) && self.matches_korean_romaja(haystack).is_some() {
            return true;
        }
        if !self.reverse_romaji.is_empty() {
            let hay_lower = haystack.to_lowercase();
            if self.reverse_romaji.iter().any(|cand| hay_lower.contains(cand)) {
                return true;
            }
        }
        false
    }

    fn find_start(&self, haystack: &str) -> Option<usize> {
        if !self.romaji {
            return haystack.to_lowercase().find(&self.raw_lower);
        }
        if let Some(m) = self.matcher.as_ref().and_then(|m| m.find(haystack)) {
            return Some(m.start());
        }
        if let Some(alt) = self.ime_nn_alt.as_deref()
            && haystack.chars().any(|c| !c.is_ascii())
            && let Some(m) = Self::build_matcher(alt).find(haystack)
        {
            return Some(m.start());
        }
        if contains_hangul(haystack) {
            return self.matches_korean_romaja(haystack);
        }
        if !self.reverse_romaji.is_empty() {
            let hay_lower = haystack.to_lowercase();
            for cand in &self.reverse_romaji {
                if let Some(pos) = hay_lower.find(cand) {
                    return Some(pos);
                }
            }
        }
        None
    }

    fn matches_korean_romaja(&self, haystack: &str) -> Option<usize> {
        if self.raw_lower.is_empty() {
            return Some(0);
        }
        let direct = romanize_korean_hangul(haystack, false);
        if let Some(pos) = direct.find(&self.raw_lower) {
            return Some(pos);
        }
        let liaison = romanize_korean_hangul(haystack, true);
        if let Some(pos) = liaison.find(&self.raw_lower) {
            return Some(pos);
        }
        None
    }
}

fn contains_hangul(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c) || ('\u{3131}'..='\u{3163}').contains(&c))
}

/// Convert Korean Hangul syllables (`U+AC00..=U+D7A3`) to Revised Romanization of Korean (lowercase).
/// When `liaison` is true, common intervocalic consonant softening before vowel-initial `ㅇ`
/// (e.g. `한국어` -> `hangugeo`) is applied in addition to direct syllable romanization (`hangukeo`).
fn romanize_korean_hangul(input: &str, liaison: bool) -> String {
    const INITIALS: [&str; 19] = [
        "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t",
        "p", "h",
    ];
    const MEDIALS: [&str; 21] = [
        "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo",
        "we", "wi", "yu", "eu", "ui", "i",
    ];
    const FINALS: [&str; 28] = [
        "", "k", "k", "k", "n", "n", "n", "t", "l", "l", "l", "l", "l", "l", "l", "l", "m", "p",
        "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
    ];
    const FINALS_LIAISON: [&str; 28] = [
        "", "g", "kk", "gs", "n", "nj", "nh", "d", "r", "lg", "lm", "lb", "ls", "lt", "lp", "lh",
        "m", "b", "bs", "s", "ss", "ng", "j", "ch", "k", "t", "p", "h",
    ];

    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() * 2);

    for (idx, &ch) in chars.iter().enumerate() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let offset = (code - 0xAC00) as usize;
            let initial = offset / (21 * 28);
            let medial = (offset % (21 * 28)) / 28;
            let final_jamo = offset % 28;

            // In Revised Romanization, ㄹ+ㄹ assimilates to "ll" (e.g. 클립 -> keullip).
            let prev_is_l_final = liaison
                && idx > 0
                && chars.get(idx - 1).is_some_and(|&pc| {
                    let pcode = pc as u32;
                    (0xAC00..=0xD7A3).contains(&pcode) && ((pcode - 0xAC00) as usize) % 28 == 8
                });
            if initial == 5 && prev_is_l_final {
                out.push('l');
            } else {
                out.push_str(INITIALS[initial]);
            }
            out.push_str(MEDIALS[medial]);
            if final_jamo != 0 {
                let next_is_vowel_initial = chars.get(idx + 1).is_some_and(|&nc| {
                    let ncode = nc as u32;
                    (0xAC00..=0xD7A3).contains(&ncode) && ((ncode - 0xAC00) as usize) / (21 * 28) == 11
                });
                if liaison && next_is_vowel_initial {
                    out.push_str(FINALS_LIAISON[final_jamo]);
                } else {
                    out.push_str(FINALS[final_jamo]);
                }
            }
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }

    out
}

/// Normalizes Japanese IME-style `nn` for `ん` before consonants or at word end
/// (e.g. `kennsaku` -> `kensaku`, `nihonngo` -> `nihongo`, `nihonn` -> `nihon`),
/// while keeping `nn` before vowels/y (`kinnyou`, `connect`) intact because
/// `ib-romaji`'s Hepburn IME mode already handles `nn` before vowels/y.
fn normalize_japanese_ime_nn(term: &str) -> Option<String> {
    let bytes = term.as_bytes();
    let mut out = String::with_capacity(term.len());
    let mut i = 0;
    let mut changed = false;

    while i < bytes.len() {
        if i + 1 < bytes.len()
            && bytes[i].eq_ignore_ascii_case(&b'n')
            && bytes[i + 1].eq_ignore_ascii_case(&b'n')
        {
            let next = bytes.get(i + 2).copied().map(|b| b.to_ascii_lowercase());
            let followed_by_vowel_or_y = matches!(
                next,
                Some(b'a' | b'i' | b'u' | b'e' | b'o' | b'y' | b'\'')
            );
            if !followed_by_vowel_or_y {
                out.push(bytes[i] as char);
                i += 2;
                changed = true;
                continue;
            }
        }
        // Safe for UTF-8: copy full char when non-ASCII
        let ch = term[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }

    changed.then_some(out)
}

/// Collects reverse CJK-to-Latin candidates for Japanese (Kana -> Romaji),
/// Korean (2-Beolsik Hangul -> QWERTY & Revised Romanization), and Chinese
/// (Hanzi -> Pinyin & Bopomofo/Zhuyin -> QWERTY).
fn reverse_cjk_to_latin_candidates(term: &str) -> Vec<String> {
    let mut out = kana_to_romaji_candidates(term);

    if let Some(ko_qwerty) = hangul_to_qwerty(term) {
        out.push(ko_qwerty);
    }
    if contains_hangul(term) {
        let romaja = romanize_korean_hangul(term, true);
        if !romaja.is_empty() && romaja != term.to_lowercase() {
            out.push(romaja);
        }
    }
    if let Some(zhuyin_qwerty) = bopomofo_to_qwerty(term) {
        out.push(zhuyin_qwerty);
    }
    out.extend(hanzi_to_pinyin_candidates(term));

    out.retain(|s| !s.is_empty());
    out.sort();
    out.dedup();
    out
}

/// Converts Korean 2-Beolsik (두벌식) Hangul syllables and compatibility Jamo
/// typed with Korean IME accidentally ON back into QWERTY Latin keystrokes
/// (e.g. `ㅗ디ㅣㅐ` -> `hello`, `랴ㅜㄷ` -> `fine`, `햣ㅗㅕㅠ` -> `github`, `견ㅅ` -> `rust`).
fn hangul_to_qwerty(term: &str) -> Option<String> {
    const INITIAL_KEYS: [&str; 19] = [
        "r", "r", "s", "e", "e", "f", "a", "q", "q", "t", "t", "d", "w", "w", "c", "z", "x", "v",
        "g",
    ];
    const MEDIAL_KEYS: [&str; 21] = [
        "k", "o", "i", "o", "j", "p", "u", "p", "h", "hk", "ho", "hl", "y", "n", "nj", "np", "nl",
        "b", "m", "ml", "l",
    ];
    const FINAL_KEYS: [&str; 28] = [
        "", "r", "r", "rt", "s", "sw", "sg", "e", "f", "fr", "fa", "fq", "ft", "fx", "fv", "fg",
        "a", "q", "qt", "t", "t", "d", "w", "c", "z", "x", "v", "g",
    ];

    let has_korean = term.chars().any(|c| {
        let u = c as u32;
        (0xAC00..=0xD7A3).contains(&u) || (0x3131..=0x3163).contains(&u)
    });
    if !has_korean {
        return None;
    }

    let mut out = String::with_capacity(term.len() * 2);
    for ch in term.chars() {
        let u = ch as u32;
        if (0xAC00..=0xD7A3).contains(&u) {
            let offset = (u - 0xAC00) as usize;
            let initial = offset / (21 * 28);
            let medial = (offset % (21 * 28)) / 28;
            let final_jamo = offset % 28;
            out.push_str(INITIAL_KEYS[initial]);
            out.push_str(MEDIAL_KEYS[medial]);
            out.push_str(FINAL_KEYS[final_jamo]);
        } else if let Some(key) = compat_jamo_to_qwerty(ch) {
            out.push_str(key);
        } else if (0xFF01..=0xFF5E).contains(&u) {
            if let Some(hw) = char::from_u32(u - 0xFEE0) {
                out.push(hw.to_ascii_lowercase());
            }
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn compat_jamo_to_qwerty(ch: char) -> Option<&'static str> {
    Some(match ch {
        'ㄱ' | 'ㄲ' => "r",
        'ㄳ' => "rt",
        'ㄴ' => "s",
        'ㄵ' => "sw",
        'ㄶ' => "sg",
        'ㄷ' | 'ㄸ' => "e",
        'ㄹ' => "f",
        'ㄺ' => "fr",
        'ㄻ' => "fa",
        'ㄼ' => "fq",
        'ㄽ' => "ft",
        'ㄾ' => "fx",
        'ㄿ' => "fv",
        'ㅀ' => "fg",
        'ㅁ' => "a",
        'ㅂ' | 'ㅃ' => "q",
        'ㅄ' => "qt",
        'ㅅ' | 'ㅆ' => "t",
        'ㅇ' => "d",
        'ㅈ' | 'ㅉ' => "w",
        'ㅊ' => "c",
        'ㅋ' => "z",
        'ㅌ' => "x",
        'ㅍ' => "v",
        'ㅎ' => "g",
        'ㅏ' => "k",
        'ㅐ' | 'ㅒ' => "o",
        'ㅑ' => "i",
        'ㅓ' => "j",
        'ㅔ' | 'ㅖ' => "p",
        'ㅕ' => "u",
        'ㅗ' => "h",
        'ㅘ' => "hk",
        'ㅙ' => "ho",
        'ㅚ' => "hl",
        'ㅛ' => "y",
        'ㅜ' => "n",
        'ㅝ' => "nj",
        'ㅞ' => "np",
        'ㅟ' => "nl",
        'ㅠ' => "b",
        'ㅡ' => "m",
        'ㅢ' => "ml",
        'ㅣ' => "l",
        _ => return None,
    })
}

/// Converts Taiwan standard Bopomofo/Zhuyin (`ㄅ`..`ㄩ`) typed with Zhuyin IME
/// accidentally ON back into QWERTY Latin keystrokes (e.g. `ㄘㄍㄠㄠㄟ` -> `hello`).
fn bopomofo_to_qwerty(term: &str) -> Option<String> {
    let has_bopomofo = term
        .chars()
        .any(|c| (0x3105..=0x3129).contains(&(c as u32)));
    if !has_bopomofo {
        return None;
    }
    let mut out = String::with_capacity(term.len());
    for ch in term.chars() {
        let mapped = match ch {
            'ㄅ' => Some('1'),
            'ㄆ' => Some('q'),
            'ㄇ' => Some('a'),
            'ㄈ' => Some('z'),
            'ㄉ' => Some('2'),
            'ㄊ' => Some('w'),
            'ㄋ' => Some('s'),
            'ㄌ' => Some('x'),
            'ㄍ' => Some('e'),
            'ㄎ' => Some('d'),
            'ㄏ' => Some('c'),
            'ㄐ' => Some('r'),
            'ㄑ' => Some('f'),
            'ㄒ' => Some('v'),
            'ㄓ' => Some('5'),
            'ㄔ' => Some('t'),
            'ㄕ' => Some('g'),
            'ㄖ' => Some('b'),
            'ㄗ' => Some('y'),
            'ㄘ' => Some('h'),
            'ㄙ' => Some('n'),
            'ㄧ' => Some('u'),
            'ㄨ' => Some('j'),
            'ㄩ' => Some('m'),
            'ㄚ' => Some('8'),
            'ㄛ' => Some('i'),
            'ㄜ' => Some('k'),
            'ㄝ' => Some(','),
            'ㄞ' => Some('9'),
            'ㄟ' => Some('o'),
            'ㄠ' => Some('l'),
            'ㄡ' => Some('.'),
            'ㄢ' => Some('0'),
            'ㄣ' => Some('p'),
            'ㄤ' => Some(';'),
            'ㄥ' => Some('/'),
            'ㄦ' => Some('-'),
            _ => None,
        };
        if let Some(m) = mapped {
            out.push(m);
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Converts Chinese Hanzi (or mixed Hanzi+ASCII) queries into Pinyin Latin candidates
/// using `ib-matcher`'s embedded Pinyin dictionary (e.g. `北京` -> `beijing`,
/// `和llo` -> `hello`, `git胡b` -> `github`, `润` -> `run`).
fn hanzi_to_pinyin_candidates(term: &str) -> Vec<String> {
    let has_hanzi = term.chars().any(|c| {
        let u = c as u32;
        (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u)
    });
    if !has_hanzi {
        return Vec::new();
    }

    const MAX_CANDIDATES: usize = 24;
    let data = &*PINYIN_DATA;
    let mut results: Vec<String> = vec![String::new()];

    for ch in term.chars() {
        let u = ch as u32;
        if (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u) {
            let mut opts: Vec<&str> = Vec::new();
            for py in data.get_pinyins(ch) {
                if let Some(s) = py.notation(PinyinNotation::Ascii)
                    && !opts.contains(&s)
                {
                    opts.push(s);
                }
            }
            if !opts.is_empty() {
                expand_candidates(&mut results, &opts, MAX_CANDIDATES);
                continue;
            }
        }
        let mut buf = [0u8; 4];
        let lc = if (0xFF01..=0xFF5E).contains(&u) {
            char::from_u32(u - 0xFEE0)
                .unwrap_or(ch)
                .to_ascii_lowercase()
        } else {
            ch.to_ascii_lowercase()
        };
        let s = lc.encode_utf8(&mut buf);
        for r in &mut results {
            r.push_str(s);
        }
    }

    results.retain(|s| !s.is_empty());
    results
}

/// Converts Japanese Kana (and fullwidth Latin) queries typed with IME accidentally ON
/// back into likely Latin keystroke candidates (e.g. `ふぃね` -> `fine`, `へっぉ` -> `hello`,
/// `かｒご` -> `cargo`, `ぎｔふｂ` -> `github`, `でｐぉｙ` -> `deploy`).
fn kana_to_romaji_candidates(term: &str) -> Vec<String> {
    let needs_reverse = term.chars().any(|c| {
        let u = c as u32;
        (0x3041..=0x3096).contains(&u) // Hiragana
            || (0x30A1..=0x30F6).contains(&u) // Katakana
            || (0xFF01..=0xFF5E).contains(&u) // Fullwidth ASCII
    });
    if !needs_reverse {
        return Vec::new();
    }

    // Normalize Katakana -> Hiragana and Fullwidth ASCII -> lowercase ASCII.
    let chars: Vec<char> = term
        .chars()
        .map(|c| {
            let u = c as u32;
            if (0x30A1..=0x30F6).contains(&u) {
                char::from_u32(u - 0x60).unwrap_or(c)
            } else if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0)
                    .unwrap_or(c)
                    .to_ascii_lowercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();

    const MAX_CANDIDATES: usize = 24;
    let mut results: Vec<String> = vec![String::new()];
    let mut i = 0usize;

    while i < chars.len() {
        // Sokuon 'っ' doubles the leading consonant of the following kana/ASCII letter
        // (e.g. へっぉ -> he + l + lo = hello, あっｐぇ -> a + p + p + le = apple).
        if chars[i] == 'っ' {
            if let Some(next_opts) = next_leading_consonants(&chars, i + 1) {
                expand_candidates(&mut results, &next_opts, MAX_CANDIDATES);
            } else {
                expand_candidates(&mut results, &["ltu", "xtu", "t"], MAX_CANDIDATES);
            }
            i += 1;
            continue;
        }

        // 2-char kana digraphs first (longest match).
        if i + 1 < chars.len()
            && let Some(opts) = digraph_romaji(chars[i], chars[i + 1])
        {
            expand_candidates(&mut results, opts, MAX_CANDIDATES);
            i += 2;
            continue;
        }

        // Single kana.
        if let Some(opts) = single_kana_romaji(chars[i]) {
            expand_candidates(&mut results, opts, MAX_CANDIDATES);
            i += 1;
            continue;
        }

        // Pass through ASCII / punctuation as-is.
        let mut buf = [0u8; 4];
        let s = chars[i].encode_utf8(&mut buf);
        for r in &mut results {
            r.push_str(s);
        }
        i += 1;
    }

    results.retain(|s| !s.is_empty());
    results.sort();
    results.dedup();
    results
}

fn expand_candidates(results: &mut Vec<String>, opts: &[&str], limit: usize) {
    if opts.is_empty() {
        return;
    }
    if opts.len() == 1 {
        let suffix = opts[0];
        for r in results.iter_mut() {
            r.push_str(suffix);
        }
        return;
    }
    let mut next = Vec::with_capacity((results.len() * opts.len()).min(limit));
    for base in results.iter() {
        for &opt in opts {
            if next.len() >= limit {
                break;
            }
            let mut s = String::with_capacity(base.len() + opt.len());
            s.push_str(base);
            s.push_str(opt);
            next.push(s);
        }
        if next.len() >= limit {
            break;
        }
    }
    *results = next;
}

fn next_leading_consonants(chars: &[char], idx: usize) -> Option<Vec<&'static str>> {
    let &c = chars.get(idx)?;
    if c.is_ascii_alphabetic() {
        let letter: &'static str = match c {
            'a' => "a", 'b' => "b", 'c' => "c", 'd' => "d", 'e' => "e", 'f' => "f", 'g' => "g",
            'h' => "h", 'i' => "i", 'j' => "j", 'k' => "k", 'l' => "l", 'm' => "m", 'n' => "n",
            'o' => "o", 'p' => "p", 'q' => "q", 'r' => "r", 's' => "s", 't' => "t", 'u' => "u",
            'v' => "v", 'w' => "w", 'x' => "x", 'y' => "y", 'z' => "z",
            _ => return None,
        };
        return Some(vec![letter]);
    }
    let opts = if idx + 1 < chars.len() {
        digraph_romaji(c, chars[idx + 1]).or_else(|| single_kana_romaji(c))
    } else {
        single_kana_romaji(c)
    }?;
    let mut leads: Vec<&'static str> = Vec::new();
    for &opt in opts {
        if let Some(first) = opt.get(0..1)
            && !leads.contains(&first)
        {
            leads.push(first);
        }
    }
    (!leads.is_empty()).then_some(leads)
}

fn digraph_romaji(a: char, b: char) -> Option<&'static [&'static str]> {
    Some(match (a, b) {
        ('ふ', 'ぁ') => &["fa"],
        ('ふ', 'ぃ') => &["fi"],
        ('ふ', 'ぇ') => &["fe"],
        ('ふ', 'ぉ') => &["fo"],
        ('ふ', 'ゅ') => &["fyu"],
        ('き', 'ゃ') => &["kya"],
        ('き', 'ゅ') => &["kyu"],
        ('き', 'ょ') => &["kyo"],
        ('し', 'ゃ') => &["sha", "sya"],
        ('し', 'ゅ') => &["shu", "syu"],
        ('し', 'ょ') => &["sho", "syo"],
        ('し', 'ぇ') => &["she", "sye"],
        ('ち', 'ゃ') => &["cha", "tya"],
        ('ち', 'ゅ') => &["chu", "tyu"],
        ('ち', 'ょ') => &["cho", "tyo"],
        ('ち', 'ぇ') => &["che", "tye"],
        ('に', 'ゃ') => &["nya"],
        ('に', 'ゅ') => &["nyu"],
        ('に', 'ょ') => &["nyo"],
        ('ひ', 'ゃ') => &["hya"],
        ('ひ', 'ゅ') => &["hyu"],
        ('ひ', 'ょ') => &["hyo"],
        ('み', 'ゃ') => &["mya"],
        ('み', 'ゅ') => &["myu"],
        ('み', 'ょ') => &["myo"],
        ('り', 'ゃ') => &["rya"],
        ('り', 'ゅ') => &["ryu"],
        ('り', 'ょ') => &["ryo"],
        ('ぎ', 'ゃ') => &["gya"],
        ('ぎ', 'ゅ') => &["gyu"],
        ('ぎ', 'ょ') => &["gyo"],
        ('じ', 'ゃ') => &["ja", "zya"],
        ('じ', 'ゅ') => &["ju", "zyu"],
        ('じ', 'ょ') => &["jo", "zyo"],
        ('じ', 'ぇ') => &["je"],
        ('び', 'ゃ') => &["bya"],
        ('び', 'ゅ') => &["byu"],
        ('び', 'ょ') => &["byo"],
        ('ぴ', 'ゃ') => &["pya"],
        ('ぴ', 'ゅ') => &["pyu"],
        ('ぴ', 'ょ') => &["pyo"],
        ('て', 'ぃ') => &["ti", "thi"],
        ('で', 'ぃ') => &["di", "dhi"],
        ('う', 'ぃ') => &["wi"],
        ('う', 'ぇ') => &["we"],
        ('う', 'ぉ') => &["wo"],
        ('ゔ', 'ぁ') => &["va"],
        ('ゔ', 'ぃ') => &["vi"],
        ('ゔ', 'ぇ') => &["ve"],
        ('ゔ', 'ぉ') => &["vo"],
        ('つ', 'ぁ') => &["tsa"],
        ('つ', 'ぃ') => &["tsi"],
        ('つ', 'ぇ') => &["tse"],
        ('つ', 'ぉ') => &["tso"],
        _ => return None,
    })
}

fn single_kana_romaji(c: char) -> Option<&'static [&'static str]> {
    Some(match c {
        'あ' => &["a"],
        'い' => &["i"],
        'う' => &["u"],
        'え' => &["e"],
        'お' => &["o"],
        'か' => &["ka", "ca"],
        'き' => &["ki"],
        'く' => &["ku", "cu"],
        'け' => &["ke"],
        'こ' => &["ko", "co"],
        'さ' => &["sa"],
        'し' => &["si", "shi", "ci"],
        'す' => &["su"],
        'せ' => &["se", "ce"],
        'そ' => &["so"],
        'た' => &["ta"],
        'ち' => &["ti", "chi"],
        'つ' => &["tu", "tsu"],
        'て' => &["te"],
        'と' => &["to"],
        'な' => &["na"],
        'に' => &["ni"],
        'ぬ' => &["nu"],
        'ね' => &["ne"],
        'の' => &["no"],
        'は' => &["ha"],
        'ひ' => &["hi"],
        'ふ' => &["fu", "hu"],
        'へ' => &["he"],
        'ほ' => &["ho"],
        'ま' => &["ma"],
        'み' => &["mi"],
        'む' => &["mu"],
        'め' => &["me"],
        'も' => &["mo"],
        'や' => &["ya"],
        'ゆ' => &["yu"],
        'よ' => &["yo"],
        'ら' => &["ra"],
        'り' => &["ri"],
        'る' => &["ru"],
        'れ' => &["re"],
        'ろ' => &["ro"],
        'わ' => &["wa"],
        'を' => &["wo"],
        'ん' => &["n"],
        'が' => &["ga"],
        'ぎ' => &["gi"],
        'ぐ' => &["gu"],
        'げ' => &["ge"],
        'ご' => &["go"],
        'ざ' => &["za"],
        'じ' => &["ji", "zi"],
        'ず' => &["zu"],
        'ぜ' => &["ze"],
        'ぞ' => &["zo"],
        'だ' => &["da"],
        'ぢ' => &["di"],
        'づ' => &["du"],
        'で' => &["de"],
        'ど' => &["do"],
        'ば' => &["ba"],
        'び' => &["bi"],
        'ぶ' => &["bu"],
        'べ' => &["be"],
        'ぼ' => &["bo"],
        'ぱ' => &["pa"],
        'ぴ' => &["pi"],
        'ぷ' => &["pu"],
        'ぺ' => &["pe"],
        'ぽ' => &["po"],
        'ゔ' => &["vu"],
        // Small kana in Japanese IME come from l-/x- keystrokes (e.g. hello -> へっぉ, apple -> あっｐぇ).
        'ぁ' => &["la", "xa"],
        'ぃ' => &["li", "xi"],
        'ぅ' => &["lu", "xu"],
        'ぇ' => &["le", "xe"],
        'ぉ' => &["lo", "xo"],
        'ゃ' => &["lya", "xya"],
        'ゅ' => &["lyu", "xyu"],
        'ょ' => &["lyo", "xyo"],
        'ー' => &["-"],
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy)]
enum NumericFilter {
    Gt(usize),
    Ge(usize),
    Lt(usize),
    Le(usize),
}

impl NumericFilter {
    fn parse_with_prefix(token: &str, prefix: &str) -> Option<Self> {
        let rest = token.strip_prefix(prefix)?;
        if let Some(n) = rest.strip_prefix(">=") {
            Some(Self::Ge(n.parse().ok()?))
        } else if let Some(n) = rest.strip_prefix("<=") {
            Some(Self::Le(n.parse().ok()?))
        } else if let Some(n) = rest.strip_prefix('>') {
            Some(Self::Gt(n.parse().ok()?))
        } else if let Some(n) = rest.strip_prefix('<') {
            Some(Self::Lt(n.parse().ok()?))
        } else {
            None
        }
    }

    fn matches(self, val: usize) -> bool {
        match self {
            Self::Gt(n) => val > n,
            Self::Ge(n) => val >= n,
            Self::Lt(n) => val < n,
            Self::Le(n) => val <= n,
        }
    }
}

fn parse_after_filter_ms(token: &str) -> Option<i64> {
    let rest = token.strip_prefix("after:")?.trim().to_ascii_lowercase();
    let delta_ms: i64 = match rest.as_str() {
        "today" => 24 * 3_600 * 1_000,
        "yesterday" => 48 * 3_600 * 1_000,
        "week" => 7 * 24 * 3_600 * 1_000,
        _ => {
            let (num_str, mult_ms) = if let Some(s) = rest.strip_suffix('m') {
                (s, 60 * 1_000i64)
            } else if let Some(s) = rest.strip_suffix('h') {
                (s, 3_600 * 1_000i64)
            } else if let Some(s) = rest.strip_suffix('d') {
                (s, 24 * 3_600 * 1_000i64)
            } else if let Some(s) = rest.strip_suffix('w') {
                (s, 7 * 24 * 3_600 * 1_000i64)
            } else {
                return None;
            };
            let n: i64 = num_str.parse().ok()?;
            n.saturating_mul(mult_ms)
        }
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some(now_ms.saturating_sub(delta_ms))
}

/// Multi-term incremental search matcher with CJK romanized search
/// (Japanese Romaji -> Kanji/Kana, Chinese Pinyin -> Hanzi, Korean Romaja -> Hangul)
/// and structured filters (`len:>100`, `uses:>2`, `app:firefox`, `after:24h`, `kind:url`).
pub struct KopipeMatcher<'a> {
    terms: Vec<TermQuery<'a>>,
    length_filters: Vec<NumericFilter>,
    uses_filters: Vec<NumericFilter>,
    app_filters: Vec<String>,
    kind_filters: Vec<crate::model::ContentKind>,
    after_ms_filters: Vec<i64>,
}

impl<'a> KopipeMatcher<'a> {
    pub fn new(query: &'a str) -> Self {
        Self::with_romaji(query, true)
    }

    pub fn with_romaji(query: &'a str, romaji_search: bool) -> Self {
        let mut terms = Vec::new();
        let mut length_filters = Vec::new();
        let mut uses_filters = Vec::new();
        let mut app_filters = Vec::new();
        let mut kind_filters = Vec::new();
        let mut after_ms_filters = Vec::new();
        for tok in query.split_whitespace().filter(|t| !t.is_empty()) {
            if let Some(lf) = NumericFilter::parse_with_prefix(tok, "len:") {
                length_filters.push(lf);
            } else if let Some(uf) = NumericFilter::parse_with_prefix(tok, "uses:") {
                uses_filters.push(uf);
            } else if let Some(app) = tok.strip_prefix("app:").filter(|s| !s.is_empty()) {
                app_filters.push(app.to_ascii_lowercase());
            } else if let Some(kind_raw) = tok.strip_prefix("kind:").filter(|s| !s.is_empty()) {
                let low = kind_raw.to_ascii_lowercase();
                if matches!(low.as_str(), "text" | "url" | "code" | "image" | "file" | "color") {
                    kind_filters.push(crate::model::ContentKind::parse(&low));
                } else {
                    terms.push(TermQuery::new(tok, romaji_search));
                }
            } else if let Some(after_ms) = parse_after_filter_ms(tok) {
                after_ms_filters.push(after_ms);
            } else {
                terms.push(TermQuery::new(tok, romaji_search));
            }
        }
        Self {
            terms,
            length_filters,
            uses_filters,
            app_filters,
            kind_filters,
            after_ms_filters,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
            && self.length_filters.is_empty()
            && self.uses_filters.is_empty()
            && self.app_filters.is_empty()
            && self.kind_filters.is_empty()
            && self.after_ms_filters.is_empty()
    }

    pub fn matches_text(&self, haystack: &str) -> bool {
        if !self.length_filters.is_empty() {
            let char_len = haystack.chars().count();
            if !self.length_filters.iter().all(|f| f.matches(char_len)) {
                return false;
            }
        }
        if self.terms.is_empty() {
            return true;
        }
        self.terms.iter().all(|m| m.is_match(haystack))
    }

    pub fn matches_item(&self, item: &HistoryItem) -> bool {
        if !self.length_filters.is_empty() {
            let char_len = item
                .text_content
                .as_deref()
                .map(|t| t.chars().count())
                .unwrap_or(0);
            if !self.length_filters.iter().all(|f| f.matches(char_len)) {
                return false;
            }
        }
        if !self.uses_filters.is_empty() {
            let uses = item.use_count as usize;
            if !self.uses_filters.iter().all(|f| f.matches(uses)) {
                return false;
            }
        }
        if !self.app_filters.is_empty() {
            let app_lower = item
                .source_app
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !self.app_filters.iter().all(|a| app_lower.contains(a)) {
                return false;
            }
        }
        if !self.kind_filters.is_empty() && !self.kind_filters.contains(&item.kind) {
            return false;
        }
        if !self.after_ms_filters.is_empty()
            && !self
                .after_ms_filters
                .iter()
                .all(|&cutoff| item.last_used_at_ms >= cutoff)
        {
            return false;
        }
        if self.terms.is_empty() {
            return true;
        }
        self.terms.iter().all(|matcher| {
            item.text_content
                .as_deref()
                .is_some_and(|t| matcher.is_match(t))
                || item
                    .source_app
                    .as_deref()
                    .is_some_and(|a| matcher.is_match(a))
                || item
                    .source_title
                    .as_deref()
                    .is_some_and(|t| matcher.is_match(t))
                || matcher.is_match(item.hostname.as_str())
                || matcher.is_match(item.kind.label())
        })
    }

    /// Higher score sorts earlier. Combines pinned boost, text-start match boost,
    /// frecency (`use_count`), and recency (`last_used_at_ms`).
    pub fn score_item(&self, item: &HistoryItem) -> i64 {
        let mut score: i64 = item.last_used_at_ms / 1_000;
        score += (item.use_count.min(100) as i64) * 300;
        if item.pinned {
            score += 3_600 * 24;
        }
        if let Some(first) = self.terms.first()
            && let Some(text) = item.text_content.as_deref()
            && let Some(pos) = first.find_start(text)
        {
            if pos == 0 {
                score += 7_200;
            } else {
                score += 1_800;
            }
        }
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            ("rireki", "クリップボード履歴"),
            ("kurippu", "クリップボード履歴"),
            ("shuuseipacchi", "修正パッチを適用"),
            ("toukyou", "東京タワー"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected romaji query '{query}' to match '{text}'"
            );
        }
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
    fn romaja_matches_korean_hangul() {
        let cases = [
            ("hangugeo", "한국어 검색 테스트"),
            ("hangukeo", "한국어 검색 테스트"),
            ("geomsaek", "한국어 검색 테스트"),
            ("annyeong", "안녕하세요 반갑습니다"),
            ("seoul", "서울특별시"),
            ("keullipbodeu", "클립보드 관리자"),
        ];
        for (query, text) in cases {
            let matcher = KopipeMatcher::new(query);
            assert!(
                matcher.matches_text(text),
                "expected Korean romaja query '{query}' to match '{text}'"
            );
        }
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
}
